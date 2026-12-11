//! The checked builders: each refuses what the crate's builder would panic
//! on, and a `Passthrough` built here reads back into what it was built from.

use super::*;
use crate::fixtures::pk;
use solana_instruction::{AccountMeta, Instruction};

fn key_of(scheme: SchemeId) -> Vec<u8> {
    vec![7; scheme.key_len()]
}

/// The Ed25519 base point, a key of large order in its canonical encoding.
const ED25519_BASE: [u8; 32] = {
    let mut key = [0x66; 32];
    key[0] = 0x58;
    key
};

/// A key of `scheme` an account can be made for.
fn creatable_key(scheme: SchemeId) -> Vec<u8> {
    match scheme {
        SchemeId::Ed25519 => ED25519_BASE.to_vec(),
        SchemeId::Falcon512 => new_falcon512_authority().0,
        SchemeId::MlDsa44 | SchemeId::Winternitz | SchemeId::Xmss => key_of(scheme),
    }
}

fn transfer(from: Pubkey, to: Pubkey) -> Instruction {
    Instruction {
        program_id: crate::ids::SYSTEM_PROGRAM_ID,
        accounts: vec![AccountMeta::new(from, true), AccountMeta::new(to, false)],
        data: vec![2, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0],
    }
}

fn with_accounts(count: usize) -> Instruction {
    Instruction {
        program_id: pk(9),
        accounts: (0..count)
            .map(|i| AccountMeta::new_readonly(pk(u8::try_from(i % 200).unwrap()), false))
            .collect(),
        data: vec![],
    }
}

/// An account of an advance that has not signed yet.
fn entry<'a>(
    scheme: SchemeId,
    key: &'a [u8],
    next_key: &'a [u8],
    signature: &'a [u8],
) -> AdvanceEntry<'a> {
    AdvanceEntry {
        scheme,
        key,
        next_key,
        signature,
    }
}

#[test]
fn a_key_of_the_wrong_length_is_refused_by_every_builder() {
    let short = [7u8; 31];
    let wrong = VectorError::KeyLength {
        scheme: "Ed25519",
        expected: 32,
        found: 31,
    };
    let ed = SchemeId::Ed25519;
    assert_eq!(initialize(&pk(1), ed, &short).unwrap_err(), wrong);
    assert_eq!(passthrough(ed, &short, &[]).unwrap_err(), wrong);
    assert_eq!(withdraw(ed, &short, &pk(1), 1).unwrap_err(), wrong);
    assert_eq!(close(ed, &short, &pk(1)).unwrap_err(), wrong);
    assert_eq!(
        advance(
            &PENDING_MESSAGE,
            u64::MAX,
            &[entry(ed, &short, &[], &[0; 64])]
        )
        .unwrap_err(),
        wrong
    );
    assert_eq!(address(&PROGRAM_ID, ed, &short).unwrap_err(), wrong);
    assert!(matches!(
        initialize_mldsa44(&pk(1), &pk(2), 1, &[5; 1311]),
        Err(VectorError::KeyLength { found: 1311, .. })
    ));
}

#[test]
fn a_signature_of_the_wrong_length_is_refused() {
    let key = key_of(SchemeId::MlDsa44);
    assert_eq!(
        advance(
            &PENDING_MESSAGE,
            u64::MAX,
            &[entry(SchemeId::MlDsa44, &key, &[], &[0; 64])]
        )
        .unwrap_err(),
        VectorError::SignatureLength {
            scheme: "ML-DSA-44",
            expected: 2420,
            found: 64
        }
    );
}

#[test]
fn an_account_is_initialized_with_its_identity_and_its_verifier() {
    for scheme in SchemeId::ALL {
        let key = creatable_key(scheme);
        let account = address(&PROGRAM_ID, scheme, &key).unwrap();
        if scheme.needs_scratch() {
            assert_eq!(
                initialize(&pk(1), scheme, &key).unwrap_err(),
                VectorError::NeedsScratch
            );
            continue;
        }
        let made = initialize(&pk(1), scheme, &key).unwrap();
        let [made] = made.as_slice() else {
            panic!("{scheme:?}: one Initialize");
        };
        assert_eq!(made.program_id, PROGRAM_ID);
        assert_eq!(made.data[0], 2);
        assert_eq!(
            made.data[1..],
            identity(scheme, &key).unwrap(),
            "{scheme:?}"
        );
        let accounts: Vec<Pubkey> = made.accounts.iter().map(|meta| meta.pubkey).collect();
        assert_eq!(
            accounts,
            vec![
                pk(1),
                account,
                crate::ids::SYSTEM_PROGRAM_ID,
                scheme.verifier()
            ]
        );
    }
}

#[test]
fn an_ml_dsa_account_is_created_through_a_scratch_account_that_signs() {
    let key = key_of(SchemeId::MlDsa44);
    let account = address(&PROGRAM_ID, SchemeId::MlDsa44, &key).unwrap();
    let made = initialize_mldsa44(&pk(1), &pk(2), 1_000, &key).unwrap();
    let programs: Vec<Pubkey> = made.iter().map(|ix| ix.program_id).collect();
    let verifier = SchemeId::MlDsa44.verifier();
    assert_eq!(
        programs,
        vec![
            crate::ids::SYSTEM_PROGRAM_ID,
            verifier,
            PROGRAM_ID,
            PROGRAM_ID,
            PROGRAM_ID,
            verifier,
        ]
    );
    // CreateAccount of the scratch, signed by it, for the prepared key.
    assert!(made[0].accounts[1].is_signer);
    assert_eq!(made[0].accounts[1].pubkey, pk(2));
    assert_eq!(
        u64::from_le_bytes(made[0].data[12..20].try_into().unwrap()),
        MLDSA44_SCRATCH_LEN as u64
    );
    // Prepare takes the key; each Initialize copies from the scratch.
    assert_eq!(made[1].data, key);
    for grow in &made[2..5] {
        assert_eq!(grow.data, vec![2]);
        assert_eq!(grow.accounts[1].pubkey, account);
        assert_eq!(grow.accounts[4].pubkey, pk(2));
    }
    // Close sends the scratch's rent back to the payer.
    assert!(made[5].data.is_empty());
    assert_eq!(made[5].accounts[1].pubkey, pk(1));
}

#[test]
fn an_advance_is_a_verify_per_account_then_the_advance() {
    let ed = ED25519_BASE;
    let wots = key_of(SchemeId::Winternitz);
    let next = [4u8; 41];
    let wots_signature = vec![9; SchemeId::Winternitz.signature_len()];
    let message = [0x33; 32];
    let built = advance(
        &message,
        1_234,
        &[
            entry(SchemeId::Ed25519, &ed, &[], &[8; 64]),
            entry(SchemeId::Winternitz, &wots, &next, &wots_signature),
        ],
    )
    .unwrap();
    let ed_account = address(&PROGRAM_ID, SchemeId::Ed25519, &ed).unwrap();
    let wots_account = address(&PROGRAM_ID, SchemeId::Winternitz, &wots).unwrap();
    let [ed_verify, wots_verify, advance_ix] = built.as_slice() else {
        panic!("two Verifys and the Advance");
    };
    assert_eq!(ed_verify.program_id, SchemeId::Ed25519.verifier());
    assert_eq!(
        ed_verify.accounts,
        vec![
            AccountMeta::new_readonly(ed_account, false),
            AccountMeta::new_readonly(Pubkey::new_from_array(message), false),
        ]
    );
    assert_eq!(ed_verify.data, verify_data(&[], &[8; 64]));
    assert_eq!(ed_verify.data.len(), SchemeId::Ed25519.verify_len());
    assert_eq!(wots_verify.program_id, SchemeId::Winternitz.verifier());
    let mut expected = vec![VERIFY_NEXT_KEY];
    expected.extend(next);
    expected.extend(&wots_signature);
    assert_eq!(wots_verify.data, expected);
    assert_eq!(wots_verify.data.len(), SchemeId::Winternitz.verify_len());

    assert_eq!(advance_ix.program_id, PROGRAM_ID);
    let mut data = vec![ADVANCE_DISCRIMINATOR];
    data.extend(1_234u64.to_le_bytes());
    assert_eq!(advance_ix.data, data);
    assert_eq!(advance_valid_until(&advance_ix.data), Some(1_234));
    assert_eq!(
        advance_ix.accounts,
        vec![
            AccountMeta::new(ed_account, false),
            AccountMeta::new(wots_account, false),
            AccountMeta::new_readonly(solana_sdk_ids::sysvar::instructions::ID, false),
        ]
    );

    // Read back, with the signature in place for writing.
    let read = read_advance(&built).unwrap();
    assert_eq!(read.named_message, message);
    assert_eq!(read.signers[1].next_key.as_deref(), Some(next.as_slice()));
    assert_eq!(
        wots_verify.data[read.signers[1].signature_at.clone()],
        wots_signature
    );
    assert_eq!(read.signers[0].signature_at, 1..65);

    let mut named = built.clone();
    name_message(&mut named, &[0x44; 32]).unwrap();
    assert_eq!(read_advance(&named).unwrap().named_message, [0x44; 32]);
}

#[test]
fn an_advance_lists_each_account_once_and_fits_one_instruction() {
    assert_eq!(
        advance(&PENDING_MESSAGE, u64::MAX, &[]).unwrap_err(),
        VectorError::NoSigners
    );

    let key = key_of(SchemeId::Ed25519);
    let twice = advance(
        &PENDING_MESSAGE,
        u64::MAX,
        &[
            entry(SchemeId::Ed25519, &key, &[], &[0; 64]),
            entry(SchemeId::Ed25519, &key, &[], &[0; 64]),
        ],
    );
    let account = address(&PROGRAM_ID, SchemeId::Ed25519, &key).unwrap();
    assert_eq!(twice.unwrap_err(), VectorError::SignerTwice(account));

    // The same bytes under two verifiers are two accounts.
    let wots_signature = vec![0; SchemeId::Winternitz.signature_len()];
    let xmss_signature = vec![0; SchemeId::Xmss.signature_len()];
    let xmss_next = xmss_next_key(&[7; 41], 1).unwrap();
    let both = advance(
        &PENDING_MESSAGE,
        u64::MAX,
        &[
            entry(SchemeId::Winternitz, &[7; 41], &[4; 41], &wots_signature),
            entry(SchemeId::Xmss, &[7; 41], &xmss_next, &xmss_signature),
        ],
    )
    .unwrap();
    assert_eq!(both.len(), 3);
    assert_ne!(both[0].accounts[0], both[1].accounts[0]);

    let keys: Vec<[u8; 32]> = (0..=254u8).map(|i| [i; 32]).collect();
    let signers: Vec<_> = keys
        .iter()
        .map(|key| entry(SchemeId::Ed25519, key, &[], &[0; 64]))
        .collect();
    assert_eq!(
        advance(&PENDING_MESSAGE, u64::MAX, &signers).unwrap_err(),
        VectorError::TooManySigners(255)
    );
    let most = advance(&PENDING_MESSAGE, u64::MAX, &signers[..254]).unwrap();
    assert_eq!(most.last().unwrap().accounts.len(), 255);
}

#[test]
fn a_verify_names_a_next_identity_only_for_a_key_that_moves_on() {
    let ed = key_of(SchemeId::Ed25519);
    assert_eq!(
        advance(
            &PENDING_MESSAGE,
            u64::MAX,
            &[entry(SchemeId::Ed25519, &ed, &[1; 32], &[0; 64])]
        )
        .unwrap_err(),
        VectorError::KeepsItsKey { scheme: "Ed25519" }
    );
    // XMSS names a key and a leaf: 45 bytes, not the key's 41.
    let xmss = key_of(SchemeId::Xmss);
    let xmss_signature = vec![0; SchemeId::Xmss.signature_len()];
    assert_eq!(
        advance(
            &PENDING_MESSAGE,
            u64::MAX,
            &[entry(SchemeId::Xmss, &xmss, &[1; 41], &xmss_signature)]
        )
        .unwrap_err(),
        VectorError::KeyLength {
            scheme: "XMSS",
            expected: 45,
            found: 41
        }
    );
    // And always one: the leaf moves on even when the key stays.
    assert_eq!(
        advance(
            &PENDING_MESSAGE,
            u64::MAX,
            &[entry(SchemeId::Xmss, &xmss, &[], &xmss_signature)]
        )
        .unwrap_err(),
        VectorError::NeedsNextKey { scheme: "XMSS" }
    );
    let wots = key_of(SchemeId::Winternitz);
    let wots_signature = vec![9; SchemeId::Winternitz.signature_len()];
    assert_eq!(
        advance(
            &PENDING_MESSAGE,
            u64::MAX,
            &[entry(SchemeId::Winternitz, &wots, &[], &wots_signature)]
        )
        .unwrap_err(),
        VectorError::NeedsNextKey {
            scheme: "Winternitz"
        }
    );
}

#[test]
fn a_passthrough_holds_what_the_program_can_call() {
    let scheme = SchemeId::Ed25519;
    let key = key_of(scheme);
    let build = |instructions: &[Instruction]| passthrough(scheme, &key, instructions);

    let many = vec![with_accounts(0); 256];
    assert_eq!(
        build(&many).unwrap_err(),
        VectorError::TooManyInstructions(256)
    );
    assert_eq!(
        build(&[with_accounts(1), with_accounts(65)]).unwrap_err(),
        VectorError::InnerAccounts {
            index: 1,
            found: 65
        }
    );
    assert!(build(&[with_accounts(MAX_INNER_ACCOUNTS)]).is_ok());
    let mut long = with_accounts(0);
    long.data = vec![0; 65_536];
    assert_eq!(
        build(&[long]).unwrap_err(),
        VectorError::InnerData {
            index: 0,
            found: 65_536
        }
    );
    // Two in front, then a program and its accounts for each: four of 62
    // and one of none is 255, the most one instruction lists.
    let mut full = vec![with_accounts(62); 4];
    full.push(with_accounts(0));
    assert_eq!(build(&full).unwrap().accounts.len(), 255);
    assert!(passthrough_fits(1, &full));
    full.push(with_accounts(0));
    assert_eq!(
        build(&full).unwrap_err(),
        VectorError::PassthroughAccounts(256)
    );
    assert!(!passthrough_fits(1, &full));
    assert!(!passthrough_fits(MAX_PASSTHROUGH_SIGNERS + 1, &[]));
}

#[test]
fn a_passthrough_built_here_reads_back_into_what_it_was_built_from() {
    for scheme in [
        SchemeId::Ed25519,
        SchemeId::MlDsa44,
        SchemeId::Xmss,
        SchemeId::Winternitz,
    ] {
        let key = key_of(scheme);
        let account = address(&PROGRAM_ID, scheme, &key).unwrap();
        let wallet = system_pda(&account);
        let inner = vec![
            transfer(wallet, pk(2)),
            // The account itself, named without a signer flag: the
            // `Passthrough` signs as the wallet, not as the account.
            withdraw(scheme, &key, &pk(3), 5).unwrap(),
            Instruction {
                program_id: pk(4),
                accounts: vec![AccountMeta::new_readonly(pk(5), false)],
                data: vec![1, 2, 3],
            },
        ];
        let built = passthrough(scheme, &key, &inner).unwrap();
        assert_eq!(built.program_id, PROGRAM_ID);
        // The program grants the wallet its signature inside the call.
        assert!(built.accounts.iter().all(|meta| !meta.is_signer));

        let read = parse_passthrough(&built).unwrap();
        assert_eq!(
            read.signers,
            vec![PassthroughSigner {
                account,
                system: true
            }],
            "{scheme:?}"
        );
        assert_eq!(read.signers[0].address(), wallet);
        assert_eq!(read.instructions, inner, "{scheme:?}");

        let rewritten = rewrite_passthrough(&built, &inner[2..]).unwrap();
        assert_eq!(
            parse_passthrough(&rewritten).unwrap().instructions,
            inner[2..]
        );
    }
}

#[test]
fn a_passthrough_of_several_signers_reads_who_signs_as_what() {
    let ed = key_of(SchemeId::Ed25519);
    let wots = key_of(SchemeId::Winternitz);
    let ed_verifier = SchemeId::Ed25519.verifier();
    let wots_verifier = SchemeId::Winternitz.verifier();
    let ed_account = address(&PROGRAM_ID, SchemeId::Ed25519, &ed).unwrap();
    let wots_account = address(&PROGRAM_ID, SchemeId::Winternitz, &wots).unwrap();
    let system = system_pda(&wots_account);
    let inner = vec![transfer(system, pk(2)), transfer(ed_account, pk(3))];
    let built = vector_core::create_passthrough_instruction(
        &[
            vector_core::PassthroughSigner::vector(&ed_verifier, &ed),
            vector_core::PassthroughSigner::system(&wots_verifier, &wots),
        ],
        &inner,
    );

    let read = parse_passthrough(&built).unwrap();
    assert_eq!(
        read.signers,
        vec![
            PassthroughSigner {
                account: ed_account,
                system: false
            },
            PassthroughSigner {
                account: wots_account,
                system: true
            },
        ]
    );
    assert_eq!(read.signers[1].address(), system);
    assert_eq!(read.instructions, inner);
}

#[test]
fn a_passthrough_that_is_not_what_the_program_runs_is_refused() {
    let key = key_of(SchemeId::Ed25519);
    let built = passthrough(SchemeId::Ed25519, &key, &[with_accounts(1)]).unwrap();

    let mut none = built.clone();
    none.data[1] = 0;
    assert!(matches!(
        parse_passthrough(&none),
        Err(VectorError::MalformedPassthrough(_))
    ));
    let mut odd = built.clone();
    odd.data[2] = 2;
    assert!(matches!(
        parse_passthrough(&odd),
        Err(VectorError::MalformedPassthrough(_))
    ));
    let mut trailing = built.clone();
    trailing.data.push(0);
    assert!(matches!(
        parse_passthrough(&trailing),
        Err(VectorError::MalformedPassthrough(_))
    ));
    let mut extra = built;
    extra.accounts.push(AccountMeta::new_readonly(pk(1), false));
    assert!(matches!(
        parse_passthrough(&extra),
        Err(VectorError::MalformedPassthrough(_))
    ));
}

#[test]
fn a_key_no_account_could_sign_for_gets_no_account() {
    let refused = |scheme: SchemeId| VectorError::KeyRefused {
        scheme: scheme.label(),
    };
    let ed = SchemeId::Ed25519;
    assert!(initialize(&pk(1), ed, &ED25519_BASE).is_ok());
    // A point of small order: the identity, and the point of order 2.
    let mut identity_point = [0u8; 32];
    identity_point[0] = 1;
    assert_eq!(
        initialize(&pk(1), ed, &identity_point).unwrap_err(),
        refused(ed)
    );
    let mut order_two = [0xff; 32];
    order_two[0] = 0xec;
    order_two[31] = 0x7f;
    assert_eq!(initialize(&pk(1), ed, &order_two).unwrap_err(), refused(ed));
    // A second encoding of the identity point: y = p + 1.
    let mut unreduced = [0xff; 32];
    unreduced[0] = 0xee;
    unreduced[31] = 0x7f;
    assert_eq!(initialize(&pk(1), ed, &unreduced).unwrap_err(), refused(ed));
    // Bytes that are no point at all.
    let off_curve = (0..=255u8)
        .map(|byte| [byte; 32])
        .find(|key| !Pubkey::new_from_array(*key).is_on_curve())
        .unwrap();
    assert_eq!(initialize(&pk(1), ed, &off_curve).unwrap_err(), refused(ed));

    // A Falcon-512 key whose coefficients are out of range does not
    // prepare.
    let falcon = SchemeId::Falcon512;
    assert_eq!(
        initialize(&pk(1), falcon, &[0xff; 897]).unwrap_err(),
        refused(falcon)
    );
    assert!(initialize(&pk(1), falcon, &creatable_key(falcon)).is_ok());

    // A key pasted in is held to the same rules.
    assert_eq!(
        parse_public_key(ed, &Pubkey::new_from_array(identity_point).to_string()).unwrap_err(),
        refused(ed)
    );
    assert_eq!(
        parse_public_key(falcon, &hex::encode([0xff; 897])).unwrap_err(),
        refused(falcon)
    );
}
