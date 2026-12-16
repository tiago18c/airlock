//! Wrapping for Vector accounts, the places of their signatures, the
//! message they name, and signing them. That what is built here lands is
//! proven in `flow-tests`.

use super::*;
use crate::fixtures::{blockhash, pk, transfer};
use crate::keys::signer::{KeypairSigner, WalletSigner};
use crate::tx::builder::{compile_v1, NonceSpec};
use crate::wallets::vector::{
    address, advance_message, parse_passthrough, read_advance, signed_message, system_pda, verify,
    PassthroughSigner, SchemeId, VectorError, VectorKey, VectorSigner, PENDING_MESSAGE, PROGRAM_ID,
};
use solana_instruction::{AccountMeta, Instruction};
use solana_sdk_ids::sysvar;

/// The nonce every account of these tests is at, unless one says.
const NONCE: [u8; 32] = [4; 32];

/// An Ed25519 key, the account it controls and that account's system PDA,
/// the wallet's address.
struct Owner {
    key: KeypairSigner,
    account: Pubkey,
    address: Pubkey,
}

impl Owner {
    fn new() -> Self {
        let key = KeypairSigner::new_random();
        let account = address(&PROGRAM_ID, SchemeId::Ed25519, key.pubkey().as_ref()).unwrap();
        let address = system_pda(&account);
        Self {
            key,
            account,
            address,
        }
    }

    fn wrap(&self) -> VectorWrap {
        VectorWrap {
            account: self.account,
            scheme: SchemeId::Ed25519,
            nonce: NONCE,
            next_key: None,
        }
    }

    fn signer(&self) -> VectorKey {
        VectorKey {
            account: self.account,
            signer: VectorSigner::Ed25519(
                KeypairSigner::from_seed(&self.key.seed_bytes()).unwrap(),
            ),
            leaf: None,
            salt: None,
            reserved_for: None,
            next_key: None,
        }
    }

    fn context(&self, nonce: [u8; 32]) -> VectorContext {
        VectorContext {
            account: self.account,
            scheme: SchemeId::Ed25519,
            nonce: Some(nonce),
            key: Some(self.key.pubkey().to_bytes().to_vec()),
            leaf_floor: 0,
            cannot_sign: None,
        }
    }
}

fn decoded(payer: Pubkey, instructions: Vec<Instruction>) -> DecodedTx {
    let wire = compile_v1(payer, instructions, None, Some(blockhash(1)))
        .unwrap()
        .wire;
    decode_v1_transaction(&wire).unwrap()
}

fn wrapped(owners: &[&Owner], instructions: Vec<Instruction>) -> DecodedTx {
    let wraps: Vec<VectorWrap> = owners.iter().map(|owner| owner.wrap()).collect();
    let wire = wrap_for_vector(
        &decoded(pk(1), instructions),
        &wraps,
        pk(1),
        blockhash(2),
        1_000,
    )
    .unwrap();
    decode_v1_transaction(&wire).unwrap()
}

#[test]
fn each_run_of_vector_instructions_becomes_one_passthrough_in_place() {
    let (a, b) = (Owner::new(), Owner::new());
    let site = decoded(
        pk(1),
        vec![
            transfer(a.address, pk(5), 1),
            transfer(a.address, pk(6), 2),
            transfer(pk(1), pk(7), 3),
            transfer(b.address, pk(8), 4),
            transfer(a.address, pk(9), 5),
        ],
    );
    let wire = wrap_for_vector(&site, &[b.wrap(), a.wrap()], pk(1), blockhash(2), 1_000).unwrap();
    let tx = decode_v1_transaction(&wire).unwrap();
    let native = tx.native_instructions();
    let programs: Vec<Pubkey> = native.iter().map(|ix| ix.program_id).collect();
    let system = crate::ids::SYSTEM_PROGRAM_ID;
    let verifier = SchemeId::Ed25519.verifier();
    assert_eq!(
        programs,
        vec![verifier, verifier, PROGRAM_ID, PROGRAM_ID, system, PROGRAM_ID]
    );
    // The Advance lists the accounts in the order they were given, and so
    // do the Verifys before it and a Passthrough that runs as both.
    assert_eq!(vector_accounts(&tx), vec![b.account, a.account]);
    assert_eq!(native[0].accounts[0].pubkey, b.account);
    assert_eq!(native[1].accounts[0].pubkey, a.account);
    // Both Verifys name the message of the transaction at both nonces.
    let read = read_advance(&native).unwrap();
    assert_ne!(read.named_message, PENDING_MESSAGE);
    assert_eq!(
        read.named_message,
        advance_message(&native, &pk(1), &[NONCE, NONCE]).unwrap()
    );
    let runs: Vec<(Vec<Pubkey>, usize)> = [3, 5]
        .map(|at| {
            let read = parse_passthrough(&native[at]).unwrap();
            let runs_as = read.signers.iter().map(|signer| signer.account).collect();
            (runs_as, read.instructions.len())
        })
        .to_vec();
    assert_eq!(
        runs,
        vec![(vec![a.account], 2), (vec![b.account, a.account], 2)]
    );
    // No account but the payer signs the new transaction.
    assert_eq!(tx.signers.len(), 1);
    // What the site's instructions had, then each signature's and each
    // Passthrough's.
    assert_eq!(
        tx.budget.compute_unit_limit,
        Some(site.stated_cu_limit() + 2 * SchemeId::Ed25519.advance_cu() + 2 * PASSTHROUGH_CU)
    );
}

#[test]
fn system_instructions_run_unchanged_as_the_system_pda() {
    let owner = Owner::new();
    // A transfer, and rent for a new account: the wallet's address belongs to
    // the System program, so neither is rewritten.
    let site = vec![
        transfer(owner.address, pk(5), 42),
        solana_system_interface::instruction::create_account(&owner.address, &pk(7), 1, 0, &pk(6)),
    ];
    let tx = wrapped(&[&owner], site.clone());
    let inner = parse_passthrough(&tx.native_instructions()[2]).unwrap();
    assert_eq!(inner.instructions, site);
    assert_eq!(
        inner.signers,
        vec![PassthroughSigner {
            account: owner.account,
            system: true,
        }]
    );
    assert_eq!(vector_accounts(&tx), vec![owner.account]);
}

#[test]
fn what_one_advance_cannot_sign_is_refused() {
    let (a, b) = (Owner::new(), Owner::new());
    let both = [a.wrap(), b.wrap()];
    let wrap = |tx: &DecodedTx| wrap_for_vector(tx, &both, pk(1), blockhash(2), 1_000);

    let plain = decoded(pk(1), vec![transfer(pk(1), pk(2), 1)]);
    assert_eq!(wrap(&plain).unwrap_err(), WrapError::NothingToWrap);

    let pays = decoded(pk(1), vec![transfer(a.address, pk(2), 1)]);
    assert_eq!(
        wrap_for_vector(&pays, &both, a.account, blockhash(2), 1_000).unwrap_err(),
        WrapError::PayerCannotSign(a.account)
    );
    // Nor can its system PDA pay: no key signs for it.
    assert_eq!(
        wrap_for_vector(&pays, &both, a.address, blockhash(2), 1_000).unwrap_err(),
        WrapError::PayerCannotSign(a.address)
    );

    let on_nonce = decode_v1_transaction(
        &compile_v1(
            pk(1),
            vec![transfer(a.address, pk(2), 1)],
            Some(NonceSpec {
                account: pk(30),
                authority: pk(1),
                hash: blockhash(3),
            }),
            None,
        )
        .unwrap()
        .wire,
    )
    .unwrap();
    assert_eq!(wrap(&on_nonce).unwrap_err(), WrapError::DurableNonce);

    let once = wrapped(&[&a], vec![transfer(a.address, pk(2), 1)]);
    assert_eq!(wrap(&once).unwrap_err(), WrapError::AlreadyWrapped);

    // Another program, asked to write a sysvar.
    let clock = Instruction {
        program_id: pk(40),
        accounts: vec![
            AccountMeta::new(a.address, true),
            AccountMeta::new(sysvar::clock::ID, false),
        ],
        data: vec![],
    };
    assert_eq!(
        wrap(&decoded(pk(1), vec![clock])).unwrap_err(),
        WrapError::Vector(VectorError::DemotedWritable(sysvar::clock::ID))
    );
}

#[test]
fn two_mldsa44_signatures_do_not_fit_in_a_v1_transaction() {
    let a = vec![1u8; SchemeId::MlDsa44.key_len()];
    let b = vec![2u8; SchemeId::MlDsa44.key_len()];
    let (a_account, b_account) = (
        address(&PROGRAM_ID, SchemeId::MlDsa44, &a).unwrap(),
        address(&PROGRAM_ID, SchemeId::MlDsa44, &b).unwrap(),
    );
    let site = decoded(
        pk(1),
        vec![
            transfer(system_pda(&a_account), pk(5), 1),
            transfer(system_pda(&b_account), pk(6), 2),
        ],
    );
    let wraps = [
        VectorWrap {
            account: a_account,
            scheme: SchemeId::MlDsa44,
            nonce: NONCE,
            next_key: None,
        },
        VectorWrap {
            account: b_account,
            scheme: SchemeId::MlDsa44,
            nonce: NONCE,
            next_key: None,
        },
    ];
    let err = wrap_for_vector(&site, &wraps, pk(1), blockhash(2), 1_000).unwrap_err();
    let message = err.to_string();
    assert!(
        message.contains("4096") && message.contains("bytes"),
        "{message}"
    );
}

/// What decides whether Vector signers fit in one transaction is what they
/// were measured to take, with no margin, plus each `Passthrough`, the
/// `Advance`: not the compute limit the site states, which is a ceiling.
/// Three MAYO-2 signers (up to 1,304,119 measured with a transfer) fit; a
/// Falcon-512 more does not. The refusal names the schemes, and says for a
/// site that its transaction cannot be signed as it is.
#[test]
fn signers_whose_signatures_take_more_than_a_transaction_may_are_refused_by_name() {
    let wrap = |scheme: SchemeId| {
        let (key, _) = crate::wallets::vector::new_held_key(scheme);
        VectorWrap {
            account: address(&PROGRAM_ID, scheme, &key).unwrap(),
            scheme,
            nonce: NONCE,
            next_key: None,
        }
    };
    let site = |wraps: &[VectorWrap], stated: Option<u32>| {
        let instructions = wraps
            .iter()
            .enumerate()
            .map(|(n, wrap)| transfer(wrap.address(), pk(5), n as u64 + 1))
            .collect();
        let budget = crate::ComputeBudgetSpec {
            cu_limit: stated,
            ..Default::default()
        };
        let wire = crate::compile_v1_budget(pk(1), instructions, None, Some(blockhash(1)), budget)
            .unwrap()
            .wire;
        decode_v1_transaction(&wire).unwrap()
    };
    let wrapped = |wraps: &[VectorWrap], stated: Option<u32>| {
        wrap_for_vector(&site(wraps, stated), wraps, pk(1), blockhash(2), 1_000)
    };
    let refused = |result: Result<Vec<u8>, WrapError>| match result {
        Err(err @ WrapError::TooMuchCompute { .. }) => Some(err),
        _ => None,
    };
    let mayo2 = [
        wrap(SchemeId::Mayo2),
        wrap(SchemeId::Mayo2),
        wrap(SchemeId::Mayo2),
    ];
    // 3 × 436,000, one `Passthrough` and the `Advance`: 1,318,000. It asks
    // for the cluster's maximum, which the margin passes.
    let wire = wrapped(&mayo2, None).expect("three MAYO-2 signers fit");
    let tx = decode_v1_transaction(&wire).unwrap();
    assert_eq!(tx.budget.compute_unit_limit, Some(MAX_CU_LIMIT));
    // So do two MAYO-2 and two Falcon-512, which their margins did not.
    let mixed = [
        wrap(SchemeId::Mayo2),
        wrap(SchemeId::Falcon512),
        wrap(SchemeId::Mayo2),
        wrap(SchemeId::Falcon512),
    ];
    assert_eq!(refused(wrapped(&mixed, None)), None);

    // A Falcon-512 more: 1,500,000.
    let more = [mayo2.to_vec(), vec![wrap(SchemeId::Falcon512)]].concat();
    let err = refused(wrapped(&more, None)).expect("refused");
    assert_eq!(
        err,
        WrapError::TooMuchCompute {
            schemes: "3 MAYO-2 and one Falcon-512".into(),
            units: 1_500_000
        }
    );
    let message = err.to_string();
    assert!(
        message.contains("1,500,000") && message.contains("1,400,000"),
        "{message}"
    );
    assert!(
        message.contains("in more than one transaction"),
        "{message}"
    );
    let for_site = err.for_site();
    assert!(
        for_site.contains("This site's transaction needs more compute")
            && for_site.contains("It cannot be signed as it is.")
            && !for_site.contains("more than one transaction"),
        "{for_site}"
    );

    // What the site states its instructions may take is a ceiling, not what
    // they take: the same three, with the 200,000 an instruction a v1
    // transaction states by default, still fit.
    assert_eq!(refused(wrapped(&mayo2, Some(600_000))), None);
    // Four MAYO-2: 1,754,000.
    let four = [mayo2.to_vec(), vec![wrap(SchemeId::Mayo2)]].concat();
    assert!(refused(wrapped(&four, None)).is_some());
}

#[test]
fn a_signature_goes_where_its_verify_says_whatever_the_context() {
    use crate::wallets::vector::{advance, xmss_next_key, AdvanceEntry};
    let ed = [7u8; 32];
    let falcon = crate::wallets::vector::new_falcon512_authority().0;
    let xmss = crate::wallets::vector::new_xmss_authority().0;
    let accounts = [
        address(&PROGRAM_ID, SchemeId::Ed25519, &ed).unwrap(),
        address(&PROGRAM_ID, SchemeId::Falcon512, &falcon).unwrap(),
        address(&PROGRAM_ID, SchemeId::Xmss, &xmss).unwrap(),
    ];
    let zeros = |scheme: SchemeId| vec![0u8; scheme.signature_len()];
    let next = xmss_next_key(&xmss, 3).unwrap();
    let (ed_zeros, falcon_zeros, xmss_zeros) = (
        zeros(SchemeId::Ed25519),
        zeros(SchemeId::Falcon512),
        zeros(SchemeId::Xmss),
    );
    let instructions = advance(
        &PENDING_MESSAGE,
        u64::MAX,
        &[
            AdvanceEntry {
                scheme: SchemeId::Ed25519,
                account: crate::wallets::vector::address(
                    &crate::wallets::vector::PROGRAM_ID,
                    SchemeId::Ed25519,
                    &ed,
                )
                .unwrap(),
                next_key: &[],
                signature: &ed_zeros,
            },
            AdvanceEntry {
                scheme: SchemeId::Falcon512,
                account: crate::wallets::vector::address(
                    &crate::wallets::vector::PROGRAM_ID,
                    SchemeId::Falcon512,
                    &falcon,
                )
                .unwrap(),
                next_key: &[],
                signature: &falcon_zeros,
            },
            AdvanceEntry {
                scheme: SchemeId::Xmss,
                account: crate::wallets::vector::address(
                    &crate::wallets::vector::PROGRAM_ID,
                    SchemeId::Xmss,
                    &xmss,
                )
                .unwrap(),
                next_key: &next,
                signature: &xmss_zeros,
            },
        ],
    )
    .unwrap();
    let tx = decoded(pk(1), instructions);

    // Each in its own Verify, after the flag and the next key, with nothing
    // known of any account.
    let places: Vec<_> = authority_slots(&tx)
        .iter()
        .map(|slot| {
            (
                slot.address,
                slot.instruction,
                slot.place,
                slot.next_key_len,
            )
        })
        .collect();
    assert_eq!(
        places,
        vec![
            (accounts[0], 0, Some((1, 64)), 0),
            (accounts[1], 1, Some((1, 666)), 0),
            (accounts[2], 2, Some((46, 1037)), 45),
        ]
    );
    // What the XMSS account holds next is read from its Verify, with its
    // scheme from the verifier.
    assert_eq!(
        advance_next_keys(&tx),
        vec![(accounts[2], SchemeId::Xmss, next)]
    );
}

#[test]
fn a_signature_made_here_verifies_over_the_message_and_needs_every_nonce() {
    let owner = Owner::new();
    let tx = wrapped(&[&owner], vec![transfer(owner.address, pk(5), 42)]);
    let keys = [owner.signer()];

    let unknown = sign_vector_authorizations(&tx.wire, &keys, &AuthContext::default());
    assert_eq!(unknown.unwrap_err(), SignError::NoNonce(owner.account));

    // At another nonce than the wrap read, the message is not the one the
    // Verify names, and nothing is signed.
    let moved = [owner.context([5; 32])];
    assert_eq!(
        sign_vector_authorizations(&tx.wire, &keys, &AuthContext { vector: &moved }).unwrap_err(),
        SignError::Vector(VectorError::MessageMismatch)
    );

    let known = [owner.context(NONCE)];
    let ctx = AuthContext { vector: &known };
    let signed = sign_vector_authorizations(&tx.wire, &keys, &ctx).unwrap();
    assert_eq!(signed.signed, 1);
    let after = decode_v1_transaction(&signed.wire).unwrap();
    let slot = authority_slots_in(&after, &ctx)[0];
    assert_eq!((slot.signed, slot.verified), (true, Some(true)));
    // Known to be over another message than the one these nonces make.
    let checked_at_moved = authority_slots_in(&after, &AuthContext { vector: &moved })[0];
    assert_eq!(checked_at_moved.verified, Some(false));

    // The same signature, checked by hand.
    let message = advance_message(&after.native_instructions(), &pk(1), &[NONCE]).unwrap();
    let signature = &after.instructions[0].data[1..65];
    let key = owner.key.pubkey().to_bytes();
    verify(SchemeId::Ed25519, &key, &message, &[], signature).unwrap();
    // Signed already, so a second press signs nothing.
    let again = sign_vector_authorizations(&signed.wire, &keys, &ctx).unwrap();
    assert_eq!((again.signed, again.wire), (0, signed.wire));
}

#[test]
fn a_signature_from_another_device_is_checked_against_the_nonce_and_the_key() {
    let owner = Owner::new();
    let tx = wrapped(&[&owner], vec![transfer(owner.address, pk(5), 42)]);
    let known = [owner.context(NONCE)];
    let ctx = AuthContext { vector: &known };
    let sign_at = |nonce: &[u8; 32]| {
        let message = advance_message(&tx.native_instructions(), &pk(1), &[*nonce]).unwrap();
        owner
            .key
            .try_sign_message(&signed_message(&message))
            .unwrap()
            .as_ref()
            .to_vec()
    };
    let insert = |nonce: &[u8; 32], signature: &[u8], ctx: &AuthContext| {
        insert_vector_signature(&tx.wire, &owner.account, nonce, signature, ctx)
    };

    // At another nonce than the account holds.
    let stale = insert(&[3; 32], &sign_at(&[3; 32]), &ctx).unwrap_err();
    assert!(stale.to_string().contains("another nonce"), "{stale}");
    // Made over something else.
    let wrong = insert(&NONCE, &sign_at(&[3; 32]), &ctx).unwrap_err();
    assert_eq!(
        wrong,
        SignError::Vector(VectorError::DoesNotVerify { scheme: "Ed25519" })
    );
    // Too short for its place.
    assert!(insert(&NONCE, &[1; 63], &ctx).is_err());

    let placed = insert(&NONCE, &sign_at(&NONCE), &ctx).unwrap();
    let slot = authority_slots_in(&decode_v1_transaction(&placed.wire).unwrap(), &ctx)[0];
    assert_eq!((slot.signed, slot.verified), (true, Some(true)));

    // A device that knows neither the nonce nor the key places it as it is.
    let blind = insert(&[3; 32], &sign_at(&[3; 32]), &AuthContext::default()).unwrap();
    let slot = authority_slots(&decode_v1_transaction(&blind.wire).unwrap())[0];
    assert_eq!((slot.signed, slot.verified), (true, None));
    // And the one that knows them finds it does not verify.
    let checked = authority_slots_in(&decode_v1_transaction(&blind.wire).unwrap(), &ctx)[0];
    assert_eq!(checked.verified, Some(false));
}

#[test]
fn a_signature_is_not_checked_without_every_other_signers_nonce() {
    let (a, b) = (Owner::new(), Owner::new());
    let tx = wrapped(
        &[&a, &b],
        vec![transfer(a.address, pk(5), 1), transfer(b.address, pk(6), 2)],
    );
    let message = advance_message(&tx.native_instructions(), &pk(1), &[NONCE, NONCE]).unwrap();
    let signature = b
        .key
        .try_sign_message(&signed_message(&message))
        .unwrap()
        .as_ref()
        .to_vec();
    // Only b's nonce and key are known here: written, not checked.
    let only_b = [b.context(NONCE)];
    let placed = insert_vector_signature(
        &tx.wire,
        &b.account,
        &NONCE,
        &signature,
        &AuthContext { vector: &only_b },
    )
    .unwrap();
    let after = decode_v1_transaction(&placed.wire).unwrap();
    let slots = authority_slots_in(&after, &AuthContext { vector: &only_b });
    assert_eq!((slots[1].signed, slots[1].verified), (true, None));
    // With a's nonce too, it is.
    let both = [a.context(NONCE), b.context(NONCE)];
    let slots = authority_slots_in(&after, &AuthContext { vector: &both });
    assert_eq!((slots[1].signed, slots[1].verified), (true, Some(true)));
    // And one made over another message is refused there.
    let mut bad = signature.clone();
    bad[0] ^= 1;
    assert!(insert_vector_signature(
        &tx.wire,
        &b.account,
        &NONCE,
        &bad,
        &AuthContext { vector: &both }
    )
    .is_err());
}

/// Instructions next to each other that different Vector accounts sign run
/// in one `Passthrough` that runs as both, and so does one both sign.
#[test]
fn adjacent_vector_instructions_share_one_passthrough() {
    let (a, b) = (Owner::new(), Owner::new());
    let both = [a.wrap(), b.wrap()];
    let mut shared = Instruction::new_with_bytes(pk(40), &[1], vec![]);
    shared.accounts = vec![
        AccountMeta::new_readonly(a.address, true),
        AccountMeta::new_readonly(b.address, true),
    ];
    let tx = decoded(
        pk(1),
        vec![
            transfer(a.address, pk(2), 1),
            transfer(b.address, pk(3), 2),
            shared,
            transfer(pk(1), pk(4), 3),
            transfer(b.address, pk(5), 4),
        ],
    );
    let wire = wrap_for_vector(&tx, &both, pk(1), blockhash(2), 1_000).unwrap();
    let wrapped = decode_v1_transaction(&wire).unwrap();
    let native = wrapped.native_instructions();
    // Two Verifys, the Advance, one Passthrough for the first three, the
    // plain transfer, and a Passthrough for the last.
    assert_eq!(native.len(), 6);
    let first = parse_passthrough(&native[3]).unwrap();
    let runs_as: Vec<Pubkey> = first.signers.iter().map(|signer| signer.account).collect();
    assert_eq!(runs_as, vec![a.account, b.account]);
    assert_eq!(first.instructions.len(), 3);
    assert_eq!(native[4].program_id, solana_system_interface::program::ID);
    let last = parse_passthrough(&native[5]).unwrap();
    assert_eq!(last.signers.len(), 1);
    assert_eq!(last.signers[0].account, b.account);
}

#[test]
fn a_note_moves_the_nonce_and_floor_and_the_scheme_is_the_transactions() {
    use crate::transport::protocol::ContextAuthorization;
    use crate::wallets::vector::{advance, xmss_next_key, AdvanceEntry};
    let xmss = crate::wallets::vector::new_xmss_authority().0;
    let falcon = crate::wallets::vector::new_falcon512_authority().0;
    let ed = [7u8; 32];
    let read = address(&PROGRAM_ID, SchemeId::Xmss, &xmss).unwrap();
    let new = address(&PROGRAM_ID, SchemeId::Falcon512, &falcon).unwrap();
    let held = address(&PROGRAM_ID, SchemeId::Ed25519, &ed).unwrap();
    let next = xmss_next_key(&xmss, 1).unwrap();
    let zeros = |scheme: SchemeId| vec![0u8; scheme.signature_len()];
    let (xz, fz, ez) = (
        zeros(SchemeId::Xmss),
        zeros(SchemeId::Falcon512),
        zeros(SchemeId::Ed25519),
    );
    let tx = decoded(
        pk(1),
        advance(
            &PENDING_MESSAGE,
            u64::MAX,
            &[
                AdvanceEntry {
                    scheme: SchemeId::Xmss,
                    account: crate::wallets::vector::address(
                        &crate::wallets::vector::PROGRAM_ID,
                        SchemeId::Xmss,
                        &xmss,
                    )
                    .unwrap(),
                    next_key: &next,
                    signature: &xz,
                },
                AdvanceEntry {
                    scheme: SchemeId::Falcon512,
                    account: crate::wallets::vector::address(
                        &crate::wallets::vector::PROGRAM_ID,
                        SchemeId::Falcon512,
                        &falcon,
                    )
                    .unwrap(),
                    next_key: &[],
                    signature: &fz,
                },
                AdvanceEntry {
                    scheme: SchemeId::Ed25519,
                    account: crate::wallets::vector::address(
                        &crate::wallets::vector::PROGRAM_ID,
                        SchemeId::Ed25519,
                        &ed,
                    )
                    .unwrap(),
                    next_key: &[],
                    signature: &ez,
                },
            ],
        )
        .unwrap(),
    );
    let note = |account: Pubkey| ContextAuthorization {
        account: account.to_bytes(),
        nonce: [4; 32],
        leaf_floor: 9,
    };
    let mut known = vec![VectorContext {
        account: read,
        scheme: SchemeId::Xmss,
        nonce: Some([1; 32]),
        key: Some(vec![2; 3]),
        leaf_floor: 0,
        cannot_sign: None,
    }];
    let recorded_as =
        |scheme: SchemeId| move |account: &Pubkey| (*account == held).then_some(scheme);

    // An account the transaction does not advance is left out.
    overlay_note(
        &mut known,
        &tx,
        &[note(read), note(new), note(pk(99))],
        recorded_as(SchemeId::Ed25519),
    )
    .unwrap();
    assert_eq!(known.len(), 2);
    assert_eq!(known[0].nonce, Some([4; 32]));
    assert_eq!(known[0].leaf_floor, 9);
    assert_eq!(known[0].key, Some(vec![2; 3]));
    assert_eq!(
        (known[1].account, known[1].scheme, known[1].key.clone()),
        (new, SchemeId::Falcon512, None)
    );
    assert_eq!(notes_for(&tx, &[note(held)])[0].scheme, SchemeId::Ed25519);

    // A transaction that names another verifier than what was read, or than
    // the wallet here, is refused, and nothing of that note is taken.
    let mut read_as_ed = known.clone();
    read_as_ed[0].scheme = SchemeId::Ed25519;
    read_as_ed[0].leaf_floor = 0;
    let refused = overlay_note(
        &mut read_as_ed,
        &tx,
        &[note(new), note(read)],
        recorded_as(SchemeId::Ed25519),
    );
    assert!(matches!(refused, Err(VectorError::NoteScheme(at)) if at == read));
    assert_eq!(read_as_ed[0].leaf_floor, 0);
    let mut changed = known.clone();
    changed[0].leaf_floor = 0;
    let refused = overlay_note(
        &mut changed,
        &tx,
        &[note(read), note(held)],
        recorded_as(SchemeId::Xmss),
    );
    assert!(matches!(refused, Err(VectorError::NoteScheme(at)) if at == held));
    assert_eq!(changed[0].leaf_floor, 0);
}

#[test]
fn a_note_carries_every_nonce_and_no_scheme() {
    let owner = Owner::new();
    let tx = wrapped(&[&owner], vec![transfer(owner.address, pk(5), 42)]);
    let known = [owner.context(NONCE)];
    let notes = authorizations_for_note(&known);
    assert_eq!(notes.len(), 1);
    assert_eq!(
        (notes[0].account, notes[0].nonce),
        (owner.account.to_bytes(), NONCE)
    );
    let back = VectorContext::from_note(&notes[0], &tx).unwrap();
    assert_eq!(back.scheme, SchemeId::Ed25519);
    assert_eq!((back.nonce, back.key.clone()), (Some(NONCE), None));
    // With what the note says alone, another device signs.
    let signed = sign_vector_authorizations(
        &tx.wire,
        &[owner.signer()],
        &AuthContext { vector: &[back] },
    )
    .unwrap();
    assert_eq!(signed.signed, 1);
}

#[test]
fn an_xmss_wrap_names_the_leaf_after_the_floor_or_a_new_key_at_zero() {
    use crate::wallets::vector::{split_xmss, XMSS_LEAVES};
    let key = crate::wallets::vector::new_xmss_authority().0;
    let named = xmss_keep(&key, 7).unwrap();
    assert_eq!(split_xmss(&named), Some((key.as_slice(), 8)));
    assert_eq!(xmss_leaf_named(&key, &named), Some(7));
    assert_eq!(
        xmss_keep(&key, XMSS_LEAVES - 1).unwrap_err(),
        VectorError::TreeExhausted
    );
    let other = crate::wallets::vector::new_xmss_authority().0;
    let rotated = xmss_rotate(&other).unwrap();
    assert_eq!(split_xmss(&rotated), Some((other.as_slice(), 0)));
    assert_eq!(xmss_leaf_named(&key, &rotated), None);
    assert_eq!(xmss_leaf_named(&other, &rotated), None);
}

#[test]
fn a_submit_signed_after_the_wrap_names_the_new_message() {
    use crate::wallets::programmatic::{programmatic_signer_address, SignerNonce};
    let owner = Owner::new();
    let authority = KeypairSigner::new_random();
    let programmatic = programmatic_signer_address(&authority.pubkey());
    let site = decoded(
        pk(1),
        vec![
            transfer(programmatic, pk(2), 5),
            transfer(owner.address, pk(3), 6),
        ],
    );
    let submitted = wrap_for_programmatic(
        &site,
        &[authority.pubkey()],
        SignerNonce {
            account: pk(9),
            authority: programmatic,
            value: blockhash(3),
        },
        pk(1),
        blockhash(1),
    )
    .unwrap();
    let wire = wrap_for_vector(
        &decode_v1_transaction(&submitted).unwrap(),
        &[owner.wrap()],
        pk(1),
        blockhash(2),
        1_000,
    )
    .unwrap();
    let named = |wire: &[u8]| {
        let tx = decode_v1_transaction(wire).unwrap();
        let read = read_advance(&tx.native_instructions()).unwrap();
        let made = advance_message(&tx.native_instructions(), &pk(1), &[NONCE]).unwrap();
        (read.named_message, made)
    };
    let (before, made) = named(&wire);
    assert_eq!(before, made);
    // The Vector key waits for the Execute.
    let known = [owner.context(NONCE)];
    let ctx = AuthContext { vector: &known };
    assert_eq!(
        sign_vector_authorizations(&wire, &[owner.signer()], &ctx)
            .unwrap()
            .signed,
        0
    );

    // Without the nonce, the Verify still names the message from before.
    let blind = sign_authorizations(&wire, &[&authority]).unwrap();
    let (stale, made) = named(&blind.wire);
    assert_eq!(stale, before);
    assert_ne!(stale, made);
    assert_eq!(
        sign_vector_authorizations(&blind.wire, &[owner.signer()], &ctx).unwrap_err(),
        SignError::Vector(VectorError::MessageMismatch)
    );

    // With it, the Verify names the message the Execute's signature makes,
    // and the Vector key signs it.
    let submitted = sign_authorizations_in(&wire, &[&authority], &ctx).unwrap();
    let (renamed, made) = named(&submitted.wire);
    assert_eq!(renamed, made);
    assert_ne!(renamed, before);
    let signed = sign_vector_authorizations(&submitted.wire, &[owner.signer()], &ctx).unwrap();
    assert_eq!(signed.signed, 1);
    let slot = authority_slots_in(&decode_v1_transaction(&signed.wire).unwrap(), &ctx)
        .into_iter()
        .find(|slot| slot.address == owner.account)
        .unwrap();
    assert_eq!(slot.verified, Some(true));
}

/// A key device that asked for another leaf: the transaction names it for
/// the XMSS account, every `Verify` names the message that makes, and every
/// signature made before is cleared, a co-signer's too. What the account
/// may not sign with is refused before anything changes.
#[test]
fn an_xmss_account_is_named_at_the_leaf_its_key_device_asked_for() {
    use crate::wallets::vector::{new_xmss_authority, split_xmss, XMSS_FORCE_ROTATE_USED};
    let other = Owner::new();
    let key = new_xmss_authority().0;
    let account = address(&PROGRAM_ID, SchemeId::Xmss, &key).unwrap();
    let xmss = VectorWrap {
        account,
        scheme: SchemeId::Xmss,
        nonce: NONCE,
        next_key: Some(xmss_keep(&key, 3).unwrap()),
    };
    let site = decoded(
        pk(1),
        vec![
            transfer(other.address, pk(5), 42),
            transfer(system_pda(&account), pk(6), 7),
        ],
    );
    let wire = wrap_for_vector(&site, &[other.wrap(), xmss], pk(1), blockhash(2), 1_000).unwrap();
    let context = |floor: u32, held: &[u8]| VectorContext {
        account,
        scheme: SchemeId::Xmss,
        nonce: Some(NONCE),
        key: Some(held.to_vec()),
        leaf_floor: floor,
        cannot_sign: None,
    };
    let known = [other.context(NONCE), context(3, &key)];
    let ctx = AuthContext { vector: &known };
    // The co-signer signs first, and the fee payer's slot is filled.
    let signed = sign_vector_authorizations(&wire, &[other.signer()], &ctx).unwrap();
    assert_eq!(signed.signed, 1);
    let tx = decode_v1_transaction(&signed.wire).unwrap();
    assert_eq!(
        xmss_leaves(&tx),
        vec![XmssLeaf {
            account,
            leaf: 3,
            signed: false
        }]
    );

    let named = name_xmss_leaf(&tx, &ctx, &account, 9).unwrap();
    let after = decode_v1_transaction(&named).unwrap();
    assert_eq!(
        xmss_leaves(&after),
        vec![XmssLeaf {
            account,
            leaf: 9,
            signed: false
        }]
    );
    let read = read_advance(&after.native_instructions()).unwrap();
    assert_eq!(
        split_xmss(read.signer(&account).unwrap().next_key.as_deref().unwrap()),
        Some((key.as_slice(), 10))
    );
    let made = advance_message(&after.native_instructions(), &pk(1), &[NONCE, NONCE]).unwrap();
    assert_eq!(read.named_message, made);
    assert!(read.signers.iter().all(|signer| !signer.signed()));
    assert!(after.signers.iter().all(|slot| !slot.filled));
    // Nothing else moved: the same instructions but the Verifys.
    let without_verifys = |tx: &DecodedTx| {
        let read = read_advance(&tx.native_instructions()).unwrap();
        tx.native_instructions()
            .into_iter()
            .enumerate()
            .filter(|(at, _)| !read.verifies().contains(at))
            .map(|(_, ix)| ix)
            .collect::<Vec<_>>()
    };
    assert_eq!(without_verifys(&after), without_verifys(&tx));
    // The co-signer signs the new message.
    let again = sign_vector_authorizations(&named, &[other.signer()], &ctx).unwrap();
    assert_eq!(again.signed, 1);

    // Below what the chain says is used.
    assert_eq!(
        name_xmss_leaf(&tx, &ctx, &account, 2).unwrap_err(),
        SignError::Vector(VectorError::LeafBelowChain {
            account,
            leaf: 2,
            lowest: 3
        })
    );
    // Among the leaves kept for a rotation.
    assert_eq!(
        name_xmss_leaf(&tx, &ctx, &account, XMSS_FORCE_ROTATE_USED).unwrap_err(),
        SignError::Vector(VectorError::LeafKeptForRotation {
            account,
            leaf: XMSS_FORCE_ROTATE_USED
        })
    );
    // The account moved to another key since.
    let moved = [other.context(NONCE), context(0, &new_xmss_authority().0)];
    assert_eq!(
        name_xmss_leaf(&tx, &AuthContext { vector: &moved }, &account, 9).unwrap_err(),
        SignError::Vector(VectorError::KeyMoved(account))
    );
    // A co-signer's nonce is needed to name the message.
    let without = [context(3, &key)];
    assert_eq!(
        name_xmss_leaf(&tx, &AuthContext { vector: &without }, &account, 9).unwrap_err(),
        SignError::NoNonce(other.account)
    );
    // An account that keeps no XMSS key names no leaf.
    assert_eq!(
        name_xmss_leaf(&tx, &ctx, &other.account, 9).unwrap_err(),
        SignError::Vector(VectorError::NoLeafNamed(other.account))
    );
}
