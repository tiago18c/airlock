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
        SchemeId::MlDsa44 | SchemeId::Xmss | SchemeId::Mayo2 => key_of(scheme),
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
    update: &'a [u8],
    signature: &'a [u8],
) -> AdvanceEntry<'a> {
    AdvanceEntry {
        scheme,
        account: address(&PROGRAM_ID, scheme, key).unwrap(),
        update,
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
    assert_eq!(address(&PROGRAM_ID, ed, &short).unwrap_err(), wrong);
    assert!(matches!(
        initialize(&pk(1), SchemeId::MlDsa44, &[5; 1311]),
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
fn an_account_is_initialized_with_its_initial_key_and_its_verifier() {
    for scheme in SchemeId::ALL {
        let key = creatable_key(scheme);
        let account = address(&PROGRAM_ID, scheme, &key).unwrap();
        let made = initialize(&pk(1), scheme, &key).unwrap().concat();
        assert_eq!(made.len(), scheme.initialize_count(), "{scheme:?}");
        let (first, later) = made.split_first().unwrap();
        // The discriminator, the length of the account's state, the key.
        assert_eq!(first.data[0], INITIALIZE_DISCRIMINATOR);
        assert_eq!(first.data[1..3], scheme.state_len().to_le_bytes());
        assert_eq!(
            first.data[3..],
            initial_key(scheme, &key).unwrap(),
            "{scheme:?}"
        );
        // The rest continue the account, with no key.
        let continued = [
            &[INITIALIZE_DISCRIMINATOR][..],
            &scheme.state_len().to_le_bytes(),
        ]
        .concat();
        for next in later {
            assert_eq!(next.data, continued);
        }
        for made in made {
            assert_eq!(made.program_id, PROGRAM_ID);
            let accounts: Vec<(Pubkey, bool, bool)> = made
                .accounts
                .iter()
                .map(|meta| (meta.pubkey, meta.is_signer, meta.is_writable))
                .collect();
            // Only the payer signs.
            assert_eq!(
                accounts,
                vec![
                    (pk(1), true, true),
                    (account, false, true),
                    (crate::ids::SYSTEM_PROGRAM_ID, false, false),
                    (scheme.verifier(), false, false)
                ]
            );
        }
    }
}

#[test]
fn a_mayo2_account_is_created_by_twelve_initializes_in_six_transactions() {
    let scheme = SchemeId::Mayo2;
    let key = key_of(scheme);
    // The first creates the account with the key and appends 7 pieces of
    // 1,024 bytes; the next ten append 10 each; the twelfth the last 9 and
    // 928 bytes, an answer short of 1,024, and so writes the nonce.
    let mut appends = vec![7 * 1024];
    appends.extend([10 * 1024; 10]);
    appends.push(9 * 1024 + 928);
    assert_eq!(scheme.initialize_appends(None), appends);
    assert_eq!(
        appends.iter().sum::<usize>(),
        scheme.identity_len() - scheme.key_len()
    );
    // Two a transaction.
    assert_eq!(scheme.initialize_transactions(None), [2, 2, 2, 2, 2, 2]);
    let made = initialize(&pk(1), scheme, &key).unwrap();
    assert_eq!(made.len(), 6);
    assert_eq!(made[0][0].data.len(), 3 + 2928);
    assert!(made.concat()[1..]
        .iter()
        .all(|ix| ix.data == [INITIALIZE_DISCRIMINATOR, 0, 0]));
    assert_eq!(scheme.initialize_cu(), Some(1_400_000));

    // Stopped after its second transaction: four left, none with the key.
    let after_two = HEADER_LEN + 2928 + 7 * 1024 + 3 * 10 * 1024;
    assert_eq!(
        scheme.initialize_transactions(Some(after_two)),
        [2, 2, 2, 2]
    );
    let left = initialize_from(&pk(1), scheme, &key, Some(after_two)).unwrap();
    assert_eq!(left.iter().map(Vec::len).collect::<Vec<_>>(), [2, 2, 2, 2]);
    assert!(left
        .concat()
        .iter()
        .all(|ix| ix.data == [INITIALIZE_DISCRIMINATOR, 0, 0]));
    // Stopped after its first `Initialize`, in a transaction of someone
    // else's: eleven left, the last alone.
    let after_one = HEADER_LEN + 2928 + 7 * 1024;
    assert_eq!(
        scheme.initialize_transactions(Some(after_one)),
        [2, 2, 2, 2, 2, 1]
    );
    // Whole, waiting only for its nonce: the one `Initialize` that writes it.
    assert_eq!(
        scheme.initialize_transactions(Some(scheme.account_len())),
        [1]
    );
}

#[test]
fn an_ml_dsa_account_is_created_by_three_initializes_in_one_transaction() {
    let key = key_of(SchemeId::MlDsa44);
    let made = initialize(&pk(1), SchemeId::MlDsa44, &key).unwrap();
    assert_eq!(made.len(), 1);
    assert_eq!(made[0].len(), 3);
    assert_eq!(made[0][0].data.len(), 3 + 1312);
    assert_eq!(SchemeId::MlDsa44.initialize_cu(), Some(1_400_000));
}

#[test]
fn an_advance_is_a_verify_per_account_then_the_advance() {
    let ed = ED25519_BASE;
    let xmss = key_of(SchemeId::Xmss);
    let next = xmss_update(6);
    let xmss_signature = vec![9; SchemeId::Xmss.signature_len()];
    let message = [0x33; 32];
    let built = advance(
        &message,
        1_234,
        &[
            entry(SchemeId::Ed25519, &ed, &[], &[8; 64]),
            entry(SchemeId::Xmss, &xmss, &next, &xmss_signature),
        ],
    )
    .unwrap();
    let ed_account = address(&PROGRAM_ID, SchemeId::Ed25519, &ed).unwrap();
    let xmss_account = address(&PROGRAM_ID, SchemeId::Xmss, &xmss).unwrap();
    let [ed_verify, xmss_verify, advance_ix] = built.as_slice() else {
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
    // A key that never changes: the signature alone.
    assert_eq!(ed_verify.data, [8; 64]);
    assert_eq!(
        ed_verify.data,
        verify_data(SchemeId::Ed25519, &[], &[8; 64])
    );
    assert_eq!(ed_verify.data.len(), SchemeId::Ed25519.verify_len());
    assert_eq!(xmss_verify.program_id, SchemeId::Xmss.verifier());
    // One update, at offset 0 of the state, 4 bytes long, then the
    // signature.
    let mut expected = vec![1, 0, 0, 4, 0];
    expected.extend(&next);
    expected.extend(&xmss_signature);
    assert_eq!(xmss_verify.data, expected);
    assert_eq!(
        xmss_verify.data,
        verify_data(SchemeId::Xmss, &next, &xmss_signature)
    );
    assert_eq!(xmss_verify.data.len(), SchemeId::Xmss.verify_len());

    assert_eq!(advance_ix.program_id, PROGRAM_ID);
    let mut data = vec![ADVANCE_DISCRIMINATOR];
    data.extend(1_234u64.to_le_bytes());
    assert_eq!(advance_ix.data, data);
    assert_eq!(advance_valid_until(&advance_ix.data), Some(1_234));
    assert_eq!(
        advance_ix.accounts,
        vec![
            AccountMeta::new(ed_account, false),
            AccountMeta::new(xmss_account, false),
            AccountMeta::new_readonly(solana_sdk_ids::sysvar::instructions::ID, false),
        ]
    );

    // Read back, with the signature in place for writing.
    let read = read_advance(&built).unwrap();
    assert_eq!(read.named_message, message);
    assert_eq!(read.signers[1].update.as_deref(), Some(next.as_slice()));
    assert_eq!(read.signers[1].next_leaf(), Some(6));
    assert_eq!(read.signers[0].update, None);
    assert_eq!(
        xmss_verify.data[read.signers[1].signature_at.clone()],
        xmss_signature
    );
    assert_eq!(read.signers[0].signature_at, 0..64);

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
fn a_verify_carries_an_update_only_for_a_key_that_moves_on() {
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
    // XMSS names the next leaf: 4 bytes, not a key's 41.
    let xmss = key_of(SchemeId::Xmss);
    let xmss_signature = vec![0; SchemeId::Xmss.signature_len()];
    assert_eq!(
        advance(
            &PENDING_MESSAGE,
            u64::MAX,
            &[entry(SchemeId::Xmss, &xmss, &[1; 41], &xmss_signature)]
        )
        .unwrap_err(),
        VectorError::UpdateLength {
            scheme: "XMSS",
            expected: 4,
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
    for scheme in [SchemeId::Ed25519, SchemeId::MlDsa44, SchemeId::Xmss] {
        let key = key_of(scheme);
        let account = address(&PROGRAM_ID, scheme, &key).unwrap();
        let wallet = system_pda(&account);
        let inner = vec![
            transfer(wallet, pk(2)),
            // The account itself, named without a signer flag: the
            // `Passthrough` signs as the wallet, not as the account.
            // (vector-signer's `Withdraw` marks it a signer, which the
            // `Passthrough` drops.)
            {
                let mut withdraw = withdraw(scheme, &key, &pk(3), 5).unwrap();
                withdraw.accounts[0].is_signer = false;
                withdraw
            },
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
    let xmss = key_of(SchemeId::Xmss);
    let ed_account = address(&PROGRAM_ID, SchemeId::Ed25519, &ed).unwrap();
    let xmss_account = address(&PROGRAM_ID, SchemeId::Xmss, &xmss).unwrap();
    let system = system_pda(&xmss_account);
    let inner = vec![transfer(system, pk(2)), transfer(ed_account, pk(3))];
    // The app runs every account as one or the other; the client crate
    // runs each as what an instruction has sign.
    let sdk = |scheme, key: &[u8], nonce| {
        super::core_tests::sdk_account(scheme, key, &pk(9), nonce, 0).approval
    };
    let prepared = vector_signer::prepare(
        &[
            sdk(SchemeId::Ed25519, &ed, [1; 32]),
            sdk(SchemeId::Xmss, &xmss, [2; 32]),
        ],
        &pk(9),
        &inner,
        &vector_signer::Options {
            before: &[],
            after: &[],
            valid_until: u64::MAX,
        },
    )
    .unwrap();
    let built = prepared
        .finish(&[vec![0; 64], vec![0; 1037]])
        .unwrap()
        .pop()
        .unwrap();

    let read = parse_passthrough(&built).unwrap();
    assert_eq!(
        read.signers,
        vec![
            PassthroughSigner {
                account: ed_account,
                system: false
            },
            PassthroughSigner {
                account: xmss_account,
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
    // Both with the sign bit set: negative zero, which the verifier refuses
    // as an encoding before it looks at the order.
    let mut negative_zero = identity_point;
    negative_zero[31] = 0x80;
    assert_eq!(
        initialize(&pk(1), ed, &negative_zero).unwrap_err(),
        refused(ed)
    );
    let mut negative_order_two = order_two;
    negative_order_two[31] = 0xff;
    assert_eq!(
        initialize(&pk(1), ed, &negative_order_two).unwrap_err(),
        refused(ed)
    );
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
