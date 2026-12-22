//! Vector wallets on the path the app takes, against the deployed program:
//! a site's transaction is rebuilt for the account, its key signs on this
//! device or another, a hot wallet pays, and the exact bytes land.

use crate::support::vector::{device_signs, note, run, Desk};
use crate::support::SOL;
use solana_instruction::AccountMeta;
use solana_pubkey::Pubkey;
use wallet_core::protocol::{decode_object, encode_object, QrObject};
use wallet_core::relay::{
    authority_slots, fit_loaded_accounts, with_blockhash, with_compute_unit_limit, AuthContext,
    ADVANCE_BASE_CU, PASSTHROUGH_CU,
};
use wallet_core::vector::{
    parse_passthrough, passthrough, SchemeId, VectorAccount, ADVANCE_DISCRIMINATOR, PROGRAM_ID,
};
use wallet_core::{
    decode_v1_transaction, Instruction, KeypairSigner, WalletSigner, SYSTEM_PROGRAM_ID,
    TOKEN_PROGRAM_ID,
};
use wallet_flows::compile::compile_fresh;

fn transfer(from: &Pubkey, to: &Pubkey, lamports: u64) -> Instruction {
    solana_system_interface::instruction::transfer(from, to, lamports)
}

fn nonce_of(desk: &Desk, account: &Pubkey) -> [u8; 32] {
    let raw = desk.chain().account(account).unwrap();
    VectorAccount::parse(&PROGRAM_ID, &raw).unwrap().nonce
}

#[test]
fn a_transfer_a_site_asked_of_a_vector_wallet_is_rebuilt_signed_here_and_lands() {
    let mut desk = Desk::new();
    let account = desk.add_vector("Quantum", true);
    let receiver = KeypairSigner::new_random().pubkey();
    let before = nonce_of(&desk, &account.account);

    // The site made the account pay, as it would for any wallet.
    let adapted = desk.rebuild(
        account.address,
        vec![transfer(&account.address, &receiver, SOL / 4)],
    );
    assert_eq!(adapted.fee_payer, desk.payer.pubkey());
    let tx = decode_v1_transaction(&adapted.wire).unwrap();
    let signers: Vec<Pubkey> = tx.signers.iter().map(|slot| slot.pubkey).collect();
    assert_eq!(signers, vec![desk.payer.pubkey()]);
    // The account's Verify, the Advance, then the transfer as the site
    // built it, inside a Passthrough that signs as the wallet's address, its
    // system PDA.
    assert_eq!(tx.instructions.len(), 3);
    assert_eq!(tx.instructions[0].program_id, SchemeId::Ed25519.verifier());
    assert_eq!(tx.instructions[1].data[0], ADVANCE_DISCRIMINATOR);
    let inner = parse_passthrough(&tx.native_instructions()[2]).unwrap();
    assert_eq!(
        inner.instructions,
        vec![transfer(&account.address, &receiver, SOL / 4)]
    );
    assert_eq!(inner.signers[0].address(), account.address);

    let signed = desk.sign(&adapted.wire, &adapted.context).unwrap();
    assert_eq!((signed.authorizations, signed.signatures), (1, 1));
    assert!(signed.authorized);
    let landed = desk.land(&signed.wire);
    println!(
        "Ed25519 transfer, rebuilt: {} CU, {} bytes",
        landed.compute_units, landed.size
    );
    // What the rebuild adds to the limit covers what the account's part
    // costs.
    let added = SchemeId::Ed25519.advance_cu() + PASSTHROUGH_CU;
    assert!(landed.compute_units < u64::from(added), "{landed:?}");
    assert_eq!(desk.chain().balance(&receiver), SOL / 4);
    assert_ne!(nonce_of(&desk, &account.account), before);
    // The key holds no lamports and signed no transaction.
    assert_eq!(desk.chain().balance(&account.key.pubkey()), 0);
}

#[test]
fn a_sites_new_mint_for_a_vector_wallet_gets_a_key_made_here_that_signs_after_the_authorization() {
    use solana_message::{Message as LegacyMessage, VersionedMessage};
    use solana_transaction::versioned::VersionedTransaction;
    let mut desk = Desk::new();
    let account = desk.add_vector("Quantum", true);
    let receiver = KeypairSigner::new_random().pubkey();
    // The site's new mint, left unsigned. A hot wallet pays its rent, since
    // a Vector account only sends lamports as a plain transfer, and the
    // account controls it and pays something too.
    let mint = KeypairSigner::new_random();
    let mut initialize = vec![20u8, 6];
    initialize.extend_from_slice(account.address.as_ref());
    initialize.push(0);
    let instructions = [
        solana_system_interface::instruction::create_account(
            &desk.payer.pubkey(),
            &mint.pubkey(),
            desk.chain().rent(82),
            82,
            &TOKEN_PROGRAM_ID,
        ),
        Instruction {
            program_id: TOKEN_PROGRAM_ID,
            accounts: vec![AccountMeta::new(mint.pubkey(), false)],
            data: initialize,
        },
        transfer(&account.address, &receiver, SOL / 4),
    ];
    let mut message = LegacyMessage::new(&instructions, Some(&account.address));
    message.recent_blockhash = desk.chain().latest_blockhash();
    let signatures = usize::from(message.header.num_required_signatures);
    let wire = wincode::serialize(&VersionedTransaction {
        signatures: vec![solana_signature::Signature::default(); signatures],
        message: VersionedMessage::Legacy(message),
    })
    .unwrap();
    let tx = wallet_core::decode_transaction(&wire, &wallet_core::LookupTables::new()).unwrap();

    let known: Vec<Pubkey> = desk
        .wallets
        .iter()
        .filter_map(wallet_core::WalletRecord::address)
        .collect();
    let routed = run(wallet_flows::request::route(
        Some(&desk.node),
        &tx,
        &[desk.payer.pubkey()],
        &known,
        true,
        false,
    ))
    .unwrap();
    let wallet_flows::request::Route::Converted(converted, keys) = routed else {
        panic!("a Vector wallet is converted");
    };
    let fresh = keys.pubkeys();
    assert_eq!(converted.replaced, vec![(mint.pubkey(), fresh[0])]);
    let adapted = desk.rebuild_wire(&converted.wire);
    let rebuilt = decode_v1_transaction(&adapted.wire).unwrap();
    assert!(rebuilt.signers.iter().any(|slot| slot.pubkey == fresh[0]));

    // The authorization and the payer first, as Sign does over two presses, then
    // the key kept for the mint.
    let signed = desk.sign(&adapted.wire, &adapted.context).unwrap();
    assert_eq!(signed.authorizations, 1);
    let signed = wallet_core::apply_local_signatures(&signed.wire, &keys.signers()).unwrap();
    assert!(decode_v1_transaction(&signed).unwrap().fully_signed());
    desk.land(&signed);
    let made = desk.chain().account(&fresh[0]).expect("the mint is made");
    assert_eq!(made.owner, TOKEN_PROGRAM_ID);
    assert_eq!(desk.chain().balance(&receiver), SOL / 4);
}

#[test]
fn a_token_transfer_owned_by_a_vector_wallet_lands() {
    let mut desk = Desk::new();
    let account = desk.add_vector("Quantum", true);
    let mint = KeypairSigner::new_random().pubkey();
    let (source, destination) = (
        KeypairSigner::new_random().pubkey(),
        KeypairSigner::new_random().pubkey(),
    );
    {
        let mut chain = desk.chain();
        chain.plant(mint, TOKEN_PROGRAM_ID, mint_data(6));
        chain.plant(
            source,
            TOKEN_PROGRAM_ID,
            token_data(&mint, &account.address, 1_000),
        );
        let other = KeypairSigner::new_random().pubkey();
        chain.plant(destination, TOKEN_PROGRAM_ID, token_data(&mint, &other, 0));
    }
    let mut data = vec![12];
    data.extend_from_slice(&400u64.to_le_bytes());
    data.push(6);
    let transfer_checked = Instruction {
        program_id: TOKEN_PROGRAM_ID,
        accounts: vec![
            AccountMeta::new(source, false),
            AccountMeta::new_readonly(mint, false),
            AccountMeta::new(destination, false),
            AccountMeta::new_readonly(account.address, true),
        ],
        data,
    };
    let adapted = desk.rebuild(desk.payer.pubkey(), vec![transfer_checked]);
    let signed = desk.sign(&adapted.wire, &adapted.context).unwrap();
    desk.land(&signed.wire);
    let amount = |address: &Pubkey| {
        let data = desk.chain().data(address);
        u64::from_le_bytes(data[64..72].try_into().unwrap())
    };
    assert_eq!((amount(&source), amount(&destination)), (600, 400));
}

/// A Vector wallet's address is its account's system PDA, which the System
/// program owns, so it pays rent like any wallet: here for a token account
/// another program creates, and for a new account sent its first SOL. The
/// hot wallet pays the fee only.
#[test]
fn a_vector_wallet_pays_rent_for_the_accounts_it_creates() {
    let mut desk = Desk::new();
    let account = desk.add_vector("Quantum", true);
    let mint = KeypairSigner::new_random().pubkey();
    desk.chain().plant(mint, TOKEN_PROGRAM_ID, mint_data(6));
    let ata =
        wallet_core::spl::associated_token_address(&account.address, &mint, &TOKEN_PROGRAM_ID);
    let fresh = KeypairSigner::new_random().pubkey();
    let token_rent = desk.chain().rent(165);
    let empty_rent = desk.chain().rent(0);

    let adapted = desk.rebuild(
        desk.payer.pubkey(),
        vec![
            wallet_core::spl::create_ata_idempotent(
                account.address,
                account.address,
                mint,
                TOKEN_PROGRAM_ID,
            ),
            transfer(&account.address, &fresh, empty_rent),
        ],
    );
    // Both run as the site built them, inside one Passthrough, after the
    // account's Verify and the Advance.
    let inner = parse_passthrough(
        &decode_v1_transaction(&adapted.wire)
            .unwrap()
            .native_instructions()[2],
    )
    .unwrap();
    assert_eq!(inner.instructions.len(), 2);
    assert!(inner.signers[0].system);

    // One lock at a time: the chain's guard lives to the end of a statement.
    let wallet_before = desk.chain().balance(&account.address);
    let payer_before = desk.chain().balance(&desk.payer.pubkey());
    let signed = desk.sign(&adapted.wire, &adapted.context).unwrap();
    desk.land(&signed.wire);

    let chain = desk.chain();
    assert_eq!(chain.data(&ata).len(), 165, "the token account is made");
    assert_eq!(chain.balance(&ata), token_rent);
    assert_eq!(chain.balance(&fresh), empty_rent);
    assert_eq!(
        wallet_before - chain.balance(&account.address),
        token_rent + empty_rent
    );
    // The hot wallet paid the fee, and no rent.
    assert!(payer_before - chain.balance(&desk.payer.pubkey()) < empty_rent);
}

#[test]
fn instructions_around_the_accounts_own_stay_where_the_site_put_them() {
    let mut desk = Desk::new();
    let account = desk.add_vector("Quantum", true);
    let payer = desk.payer.pubkey();
    let [first, second, third] = [(); 3].map(|_| KeypairSigner::new_random().pubkey());
    let adapted = desk.rebuild(
        payer,
        vec![
            transfer(&payer, &first, SOL),
            transfer(&account.address, &second, SOL / 2),
            transfer(&payer, &third, SOL),
        ],
    );
    let tx = decode_v1_transaction(&adapted.wire).unwrap();
    let programs: Vec<Pubkey> = tx.instructions.iter().map(|ix| ix.program_id).collect();
    assert_eq!(
        programs,
        vec![
            SchemeId::Ed25519.verifier(),
            PROGRAM_ID,
            SYSTEM_PROGRAM_ID,
            PROGRAM_ID,
            SYSTEM_PROGRAM_ID
        ]
    );
    let signed = desk.sign(&adapted.wire, &adapted.context).unwrap();
    desk.land(&signed.wire);
    let chain = desk.chain();
    assert_eq!(
        [first, second, third].map(|key| chain.balance(&key)),
        [SOL, SOL / 2, SOL]
    );
}

#[test]
fn two_vector_wallets_on_two_devices_sign_one_advance_in_either_order() {
    for second_first in [false, true] {
        let mut desk = Desk::new();
        let a = desk.add_vector("A", false);
        let b = desk.add_vector("B", false);
        let receiver = KeypairSigner::new_random().pubkey();
        let adapted = desk.rebuild(
            desk.payer.pubkey(),
            vec![
                transfer(&a.address, &receiver, 1_000_000),
                transfer(&b.address, &receiver, 2_000_000),
            ],
        );
        let tx = decode_v1_transaction(&adapted.wire).unwrap();
        // A Verify for each, one Advance for both, and one Passthrough that
        // runs as both.
        assert_eq!(tx.instructions.len(), 4);
        let slots = authority_slots(&tx);
        assert_eq!(slots.len(), 2);
        assert_eq!(
            slots.iter().map(|slot| slot.address).collect::<Vec<_>>(),
            vec![a.account, b.account]
        );
        // Each has its own Verify, which says where its signature goes
        // without any context.
        assert!(slots.iter().all(|slot| slot.place.is_some()));

        // Each device sees the transaction and the note, never the other's key.
        let shown = note(&adapted.context);
        let from_a = device_signs(&adapted.wire, &a.key, &shown);
        let from_b = device_signs(&adapted.wire, &b.key, &shown);
        let order = if second_first {
            [from_b, from_a]
        } else {
            [from_a, from_b]
        };
        let mut wire = adapted.wire.clone();
        for object in order {
            wire = desk.accept(&wire, &object, &adapted.context);
        }
        let signed = desk.sign(&wire, &adapted.context).unwrap();
        assert_eq!((signed.authorizations, signed.signatures), (0, 1));
        let landed = desk.land(&signed.wire);
        println!("Two Ed25519 accounts: {} CU", landed.compute_units);
        let added = 2 * SchemeId::Ed25519.advance_cu() + PASSTHROUGH_CU;
        assert!(landed.compute_units < u64::from(added), "{landed:?}");
        assert_eq!(desk.chain().balance(&receiver), 3_000_000);
    }
}

#[test]
fn a_new_blockhash_and_new_limits_after_signing_still_land() {
    let mut desk = Desk::new();
    let account = desk.add_vector("Quantum", false);
    let receiver = KeypairSigner::new_random().pubkey();
    let adapted = desk.rebuild(
        desk.payer.pubkey(),
        vec![transfer(&account.address, &receiver, SOL / 2)],
    );
    let object = device_signs(&adapted.wire, &account.key, &note(&adapted.context));
    let wire = desk.accept(&adapted.wire, &object, &adapted.context);

    // Other transactions land while it is away, and it comes back to a new
    // blockhash. The authorization does not cover the blockhash or the
    // TransactionConfig limits.
    let wire = {
        let mut chain = desk.chain();
        let before = chain.latest_blockhash();
        let treasury = chain.treasury;
        chain
            .send(
                &[&desk.payer],
                vec![transfer(&desk.payer.pubkey(), &treasury, 1)],
            )
            .unwrap();
        assert_ne!(chain.latest_blockhash(), before);
        with_blockhash(&wire, chain.latest_blockhash()).unwrap()
    };
    let before = decode_v1_transaction(&wire).unwrap();
    // A rebuild measured before the authorization was signed leaves compute
    // at the network maximum, so the limit moves down from there.
    let limit = before.budget.compute_unit_limit.unwrap_or(200_000);
    let changed = if limit > 1_350_000 {
        limit - 50_000
    } else {
        limit + 50_000
    };
    let wire = with_compute_unit_limit(&wire, changed).unwrap();
    let wire = fit_loaded_accounts(&wire, 800_000).unwrap();
    let after = decode_v1_transaction(&wire).unwrap();
    assert_eq!(after.budget.compute_unit_limit, Some(changed));
    assert!(authority_slots(&after).iter().all(|slot| slot.signed));
    let signed = desk.sign(&wire, &adapted.context).unwrap();
    desk.land(&signed.wire);
    assert_eq!(desk.chain().balance(&receiver), SOL / 2);
}

#[test]
fn a_signature_does_not_outlive_its_nonce_or_its_instructions() {
    let mut desk = Desk::new();
    let account = desk.add_vector("Quantum", false);
    let receiver = KeypairSigner::new_random().pubkey();
    let pay = |lamports| vec![transfer(&account.address, &receiver, lamports)];
    // Two transactions rebuilt and signed at the same nonce.
    let first = desk.rebuild(desk.payer.pubkey(), pay(SOL / 10));
    let second = desk.rebuild(desk.payer.pubkey(), pay(SOL / 5));
    let signed: Vec<Vec<u8>> = [&first, &second]
        .map(|adapted| {
            let object = device_signs(&adapted.wire, &account.key, &note(&adapted.context));
            desk.accept(&adapted.wire, &object, &adapted.context)
        })
        .to_vec();

    // The first, changed after it was signed to pay more: Sign finds that
    // the signature no longer verifies.
    let key = account.key.pubkey().to_bytes();
    let mut changed = decode_v1_transaction(&signed[0])
        .unwrap()
        .native_instructions();
    let more = [transfer(&account.address, &receiver, SOL / 2)];
    let last = changed.len() - 1;
    changed[last] = passthrough(SchemeId::Ed25519, &key, &more).unwrap();
    let (changed, _) = run(compile_fresh(&desk.node, desk.payer.pubkey(), changed)).unwrap();
    let err = desk.sign(&changed, &first.context).unwrap_err();
    assert!(err.contains("no longer verifies"), "{err}");

    let done = desk.sign(&signed[0], &first.context).unwrap();
    desk.land(&done.wire);
    // The nonce moved: the second no longer verifies, and Sign says so
    // before the payer signs.
    let err = desk.sign(&signed[1], &second.context).unwrap_err();
    assert!(err.contains("no longer verifies"), "{err}");
    assert_eq!(desk.chain().balance(&receiver), SOL / 10);
}

#[test]
fn a_payer_no_instruction_names_can_be_replaced_after_the_account_signed() {
    let mut desk = Desk::new();
    let account = desk.add_vector("Quantum", false);
    let receiver = KeypairSigner::new_random().pubkey();
    let adapted = desk.rebuild(
        desk.payer.pubkey(),
        vec![transfer(&account.address, &receiver, SOL / 2)],
    );
    let object = device_signs(&adapted.wire, &account.key, &note(&adapted.context));
    let wire = desk.accept(&adapted.wire, &object, &adapted.context);

    // The message the account signed does not name the payer, so another
    // one can pay.
    let other = KeypairSigner::new_random();
    desk.chain().fund(&other.pubkey(), SOL);
    let tx = decode_v1_transaction(&wire).unwrap();
    let swap = wallet_core::adapt::PayerSwap {
        from: desk.payer.pubkey(),
        to: other.pubkey(),
    };
    let swapped = wallet_core::adapt::swap_fee_payer(&tx, &swap).unwrap();
    let swapped = wallet_core::apply_local_signatures(&swapped, &[&other]).unwrap();
    desk.land(&swapped);
    assert_eq!(desk.chain().balance(&receiver), SOL / 2);
}

#[test]
fn swapping_to_a_payer_an_instruction_names_voids_the_authorization() {
    let mut desk = Desk::new();
    let account = desk.add_vector("Quantum", false);
    let named = KeypairSigner::new_random();
    desk.chain().fund(&named.pubkey(), SOL);
    // A top-level transfer that names `named`. It stays outside the
    // Passthrough, so the digest covers its account flags.
    let adapted = desk.rebuild(
        desk.payer.pubkey(),
        vec![
            transfer(&account.address, &desk.payer.pubkey(), SOL / 10),
            transfer(&desk.payer.pubkey(), &named.pubkey(), 1),
        ],
    );
    let object = device_signs(&adapted.wire, &account.key, &note(&adapted.context));
    let wire = desk.accept(&adapted.wire, &object, &adapted.context);
    let tx = decode_v1_transaction(&wire).unwrap();
    assert!(authority_slots(&tx).iter().all(|slot| slot.signed));

    // Making `named` the fee payer changes the flags the account signed.
    let swap = wallet_core::adapt::PayerSwap {
        from: desk.payer.pubkey(),
        to: named.pubkey(),
    };
    let swapped = wallet_core::adapt::swap_fee_payer(&tx, &swap).unwrap();
    let err = desk.sign(&swapped, &adapted.context).unwrap_err();
    assert!(err.contains("no longer verifies"), "{err}");
}

#[test]
fn an_mldsa44_vector_wallet_signs_a_transfer_that_lands() {
    let mut desk = Desk::new();
    let account = desk.add_mldsa("Dilithium");
    let receiver = KeypairSigner::new_random().pubkey();
    let before = nonce_of(&desk, &account.account);

    let adapted = desk.rebuild(
        account.address,
        vec![transfer(&account.address, &receiver, SOL / 4)],
    );
    let signed = desk.sign(&adapted.wire, &adapted.context).unwrap();
    assert_eq!((signed.authorizations, signed.signatures), (1, 1));
    let landed = desk.land(&signed.wire);
    println!(
        "ML-DSA-44 transfer, rebuilt: {} CU, {} bytes",
        landed.compute_units, landed.size
    );
    let added = SchemeId::MlDsa44.advance_cu() + PASSTHROUGH_CU;
    assert!(landed.compute_units < u64::from(added), "{landed:?}");
    assert_eq!(desk.chain().balance(&receiver), SOL / 4);
    assert_ne!(nonce_of(&desk, &account.account), before);
}

#[test]
fn a_key_that_never_moves_made_from_a_phrase_signs_and_signs_again_once_restored() {
    for scheme in [
        SchemeId::Ed25519,
        SchemeId::MlDsa44,
        SchemeId::Falcon512,
        SchemeId::Mayo2,
    ] {
        let mut desk = Desk::new();
        let account = desk.add_phrase("Words", scheme, PHRASE);
        let receiver = KeypairSigner::new_random().pubkey();
        let send = |desk: &mut Desk| {
            let adapted = desk.rebuild(
                account.address,
                vec![transfer(&account.address, &receiver, SOL / 8)],
            );
            let signed = desk.sign(&adapted.wire, &adapted.context).unwrap();
            desk.land(&signed.wire);
        };
        send(&mut desk);
        assert_eq!(desk.chain().balance(&receiver), SOL / 8, "{scheme:?}");

        // The device is lost. The words make the same key on another one,
        // which signs like the first: the key has no leaves to have spent.
        desk.restore_from_phrase(account.wallet, PHRASE);
        send(&mut desk);
        assert_eq!(desk.chain().balance(&receiver), SOL / 4, "{scheme:?}");
    }
}

#[test]
fn a_mayo2_vector_wallet_signs_a_transfer_that_lands() {
    let mut desk = Desk::new();
    let account = desk.add_mayo2("MAYO");
    let receiver = KeypairSigner::new_random().pubkey();
    let before = nonce_of(&desk, &account.account);

    let adapted = desk.rebuild(
        account.address,
        vec![transfer(&account.address, &receiver, SOL / 4)],
    );
    let signed = desk.sign(&adapted.wire, &adapted.context).unwrap();
    assert_eq!((signed.authorizations, signed.signatures), (1, 1));
    let landed = desk.land(&signed.wire);
    println!(
        "MAYO-2 transfer, rebuilt: {} CU, {} bytes",
        landed.compute_units, landed.size
    );
    let added = SchemeId::Mayo2.advance_cu() + PASSTHROUGH_CU;
    assert!(landed.compute_units < u64::from(added), "{landed:?}");
    assert_eq!(desk.chain().balance(&receiver), SOL / 4);
    assert_ne!(nonce_of(&desk, &account.account), before);
}

#[test]
fn a_mayo2_and_a_falcon_and_an_ed25519_account_sign_one_advance_together() {
    let mut desk = Desk::new();
    let mayo = desk.add_mayo2("MAYO");
    let falcon = desk.add_falcon("Falcon");
    let ed = desk.add_vector("Ed", true);
    let receiver = KeypairSigner::new_random().pubkey();

    let adapted = desk.rebuild(
        desk.payer.pubkey(),
        vec![
            transfer(&mayo.address, &receiver, SOL / 8),
            transfer(&falcon.address, &receiver, SOL / 8),
            transfer(&ed.address, &receiver, SOL / 8),
        ],
    );
    let signed = desk.sign(&adapted.wire, &adapted.context).unwrap();
    assert_eq!(signed.authorizations, 3);
    let landed = desk.land(&signed.wire);
    println!(
        "MAYO-2+Falcon-512+Ed25519 Advance: {} CU, {} bytes",
        landed.compute_units, landed.size
    );
    let added = SchemeId::Mayo2.advance_cu()
        + SchemeId::Falcon512.advance_cu()
        + SchemeId::Ed25519.advance_cu()
        + PASSTHROUGH_CU;
    assert!(landed.compute_units < u64::from(added), "{landed:?}");
    assert_eq!(desk.chain().balance(&receiver), 3 * SOL / 8);
    for held in [&mayo.account, &falcon.account, &ed.account] {
        assert_eq!(
            nonce_of(&desk, held),
            nonce_of(&desk, &mayo.account),
            "one message for all"
        );
    }
}

/// Three MAYO-2 accounts sign one advance, which lands under the cluster's
/// maximum: the app does not refuse them, though their margined budgets
/// (3 × 515,000) pass it. What they take is under what it counts to refuse
/// more than fits.
#[test]
fn three_mayo2_accounts_sign_one_advance_that_lands() {
    let mut desk = Desk::new();
    let held = [
        desk.add_mayo2("MAYO 1"),
        desk.add_mayo2("MAYO 2"),
        desk.add_mayo2("MAYO 3"),
    ];
    let receiver = KeypairSigner::new_random().pubkey();

    let adapted = desk.rebuild(
        desk.payer.pubkey(),
        held.iter()
            .map(|one| transfer(&one.address, &receiver, SOL / 8))
            .collect(),
    );
    let signed = desk.sign(&adapted.wire, &adapted.context).unwrap();
    assert_eq!(signed.authorizations, 3);
    let landed = desk.land(&signed.wire);
    println!(
        "3 × MAYO-2 Advance: {} CU, {} bytes",
        landed.compute_units, landed.size
    );
    let counted = 3 * SchemeId::Mayo2.signature_cu() + PASSTHROUGH_CU + ADVANCE_BASE_CU;
    assert!(
        landed.compute_units < u64::from(counted),
        "{landed:?} over the {counted} counted"
    );
    assert!(3 * SchemeId::Mayo2.advance_cu() > 1_400_000);
    assert_eq!(desk.chain().balance(&receiver), 3 * SOL / 8);
}

#[test]
fn a_falcon512_vector_wallet_signs_a_transfer_that_lands() {
    let mut desk = Desk::new();
    let account = desk.add_falcon("Falcon");
    let receiver = KeypairSigner::new_random().pubkey();
    let before = nonce_of(&desk, &account.account);

    let adapted = desk.rebuild(
        account.address,
        vec![transfer(&account.address, &receiver, SOL / 4)],
    );
    let signed = desk.sign(&adapted.wire, &adapted.context).unwrap();
    assert_eq!((signed.authorizations, signed.signatures), (1, 1));
    let landed = desk.land(&signed.wire);
    println!(
        "Falcon-512 transfer, rebuilt: {} CU, {} bytes",
        landed.compute_units, landed.size
    );
    let added = SchemeId::Falcon512.advance_cu() + PASSTHROUGH_CU;
    assert!(landed.compute_units < u64::from(added), "{landed:?}");
    assert_eq!(desk.chain().balance(&receiver), SOL / 4);
    assert_ne!(nonce_of(&desk, &account.account), before);
}

#[test]
fn an_xmss_vector_wallet_signs_a_transfer_that_lands() {
    let mut desk = Desk::new();
    let account = desk.add_xmss("Tree");
    let receiver = KeypairSigner::new_random().pubkey();
    let before = nonce_of(&desk, &account.account);

    let adapted = desk.rebuild(
        account.address,
        vec![transfer(&account.address, &receiver, SOL / 4)],
    );
    let signed = desk.sign(&adapted.wire, &adapted.context).unwrap();
    assert_eq!((signed.authorizations, signed.signatures), (1, 1));
    // A second press over the same digest reuses the leaf (retry cache).
    let again = desk.sign(&adapted.wire, &adapted.context).unwrap();
    assert_eq!(signed.wire, again.wire);
    let landed = desk.land(&signed.wire);
    println!(
        "XMSS transfer, rebuilt: {} CU, {} bytes",
        landed.compute_units, landed.size
    );
    let added = SchemeId::Xmss.advance_cu() + PASSTHROUGH_CU;
    assert!(landed.compute_units < u64::from(added), "{landed:?}");
    assert_eq!(desk.chain().balance(&receiver), SOL / 4);
    assert_ne!(nonce_of(&desk, &account.account), before);
    assert_eq!(
        VectorAccount::parse(
            &PROGRAM_ID,
            &desk.chain().account(&account.account).unwrap()
        )
        .unwrap()
        .next_leaf(),
        Some(1)
    );
}

#[test]
fn the_key_device_rotates_an_xmss_account_without_a_node_and_signs_with_the_next_key() {
    let mut desk = Desk::new();
    let account = desk.add_xmss("Tree");
    let receiver = KeypairSigner::new_random().pubkey();

    // One transaction lands, and a second is signed and never sent: the
    // account may be at either nonce, as far as the key device knows.
    let first = desk.rebuild(
        account.address,
        vec![transfer(&account.address, &receiver, SOL / 8)],
    );
    let signed = desk.sign(&first.wire, &first.context).unwrap();
    desk.land(&signed.wire);
    let second = desk.rebuild(
        account.address,
        vec![transfer(&account.address, &receiver, SOL / 8)],
    );
    desk.sign(&second.wire, &second.context).unwrap();

    // The key device signs the rotation at both, and the QR carries it.
    let rotation = desk.sign_rotation(account.wallet);
    assert_eq!(rotation.signed.len(), 2);
    // Pressed again, it shows the same signatures, at the same nonces and
    // not at its own digests, and spends no leaf on them.
    let leaves = desk
        .leaf_marks
        .next_leaf(&account.address, &rotation_key(&desk, account.wallet));
    let again = desk.sign_rotation(account.wallet);
    assert_eq!(again, rotation);
    assert_eq!(
        desk.leaf_marks
            .next_leaf(&account.address, &rotation_key(&desk, account.wallet)),
        leaves
    );
    let carried =
        match decode_object(&encode_object(&QrObject::KeyRotation(rotation.clone())).unwrap())
            .unwrap()
        {
            QrObject::KeyRotation(rotation) => rotation,
            other => panic!("{other:?}"),
        };
    let first_key = desk
        .wallets
        .iter()
        .find(|wallet| wallet.id == account.wallet)
        .and_then(|wallet| wallet.kind.vector_settings())
        .unwrap()
        .key
        .to_vec();

    // The online device picks the one at the account's nonce, and pays.
    desk.past_creation(
        &wallet_core::vector::WalletKeys::new(wallet_core::vector::SchemeId::Xmss, &first_key)
            .unwrap()
            .account,
    );
    let prepared = run(wallet_flows::vector::rotate(
        &desk.node,
        desk.payer.pubkey(),
        &wallet_core::vector::WalletKeys::new(SchemeId::Xmss, &first_key).unwrap(),
        &carried,
    ))
    .unwrap();
    let paid = desk.sign(&prepared.wire, &[]).unwrap();
    assert_eq!((paid.authorizations, paid.signatures), (0, 1));
    let landed = desk.land_rotation(account.wallet, &carried, &paid.wire);
    println!(
        "XMSS rotation: {} CU, {} bytes",
        landed.compute_units, landed.size
    );
    let held = VectorAccount::parse(
        &PROGRAM_ID,
        &desk.chain().account(&account.account).unwrap(),
    )
    .unwrap();
    assert_eq!(held.current_key(), Some(rotation.next_key.as_slice()));
    assert_eq!(held.next_leaf(), Some(0));

    // Sent again, it is refused: the account holds the key already.
    desk.past_creation(
        &wallet_core::vector::WalletKeys::new(wallet_core::vector::SchemeId::Xmss, &first_key)
            .unwrap()
            .account,
    );
    assert!(run(wallet_flows::vector::rotate(
        &desk.node,
        desk.payer.pubkey(),
        &wallet_core::vector::WalletKeys::new(SchemeId::Xmss, &first_key).unwrap(),
        &carried,
    ))
    .is_err());

    // The account holds the rotation's next key, so the key device
    // installs it before it signs, and the transfer lands.
    let third = desk.rebuild(
        account.address,
        vec![transfer(&account.address, &receiver, SOL / 8)],
    );
    let signed = desk.sign(&third.wire, &third.context).unwrap();
    assert_eq!(signed.authorizations, 1);
    desk.land(&signed.wire);
    assert_eq!(desk.chain().balance(&receiver), SOL / 4);
    let settings = desk
        .wallets
        .iter()
        .find(|wallet| wallet.id == account.wallet)
        .unwrap();
    assert_eq!(settings.vector_prepared_next_key(), None);
}

#[test]
fn a_rotation_signed_before_the_account_moved_on_is_refused_online() {
    let mut desk = Desk::new();
    let account = desk.add_xmss("Tree");
    let receiver = KeypairSigner::new_random().pubkey();
    let first = desk.rebuild(
        account.address,
        vec![transfer(&account.address, &receiver, SOL / 8)],
    );
    desk.sign(&first.wire, &first.context).unwrap();
    // Made while the first transaction is out, at both nonces.
    let rotation = desk.sign_rotation(account.wallet);
    let first_key = desk
        .wallets
        .iter()
        .find(|wallet| wallet.id == account.wallet)
        .and_then(|wallet| wallet.kind.vector_settings())
        .unwrap()
        .key
        .to_vec();
    // Land the first, then another the online device built without the
    // key device: neither of the rotation's nonces is the account's now.
    let signed = desk.sign(&first.wire, &first.context).unwrap();
    desk.land(&signed.wire);
    let second = desk.rebuild(
        account.address,
        vec![transfer(&account.address, &receiver, SOL / 8)],
    );
    let signed = desk.sign(&second.wire, &second.context).unwrap();
    desk.land(&signed.wire);
    desk.past_creation(
        &wallet_core::vector::WalletKeys::new(wallet_core::vector::SchemeId::Xmss, &first_key)
            .unwrap()
            .account,
    );
    assert!(run(wallet_flows::vector::rotate(
        &desk.node,
        desk.payer.pubkey(),
        &wallet_core::vector::WalletKeys::new(SchemeId::Xmss, &first_key).unwrap(),
        &rotation,
    ))
    .is_err());
}

const PHRASE: &str = "legal winner thank year wave sausage worth useful legal winner thank yellow";

/// The rotation the key device signs, sent and paid for online, landed.
fn rotate_and_land(desk: &mut Desk, wallet: wallet_core::WalletId) -> Vec<u8> {
    let rotation = desk.sign_rotation(wallet);
    let first_key = desk
        .wallets
        .iter()
        .find(|w| w.id == wallet)
        .and_then(|w| w.kind.vector_settings())
        .unwrap()
        .key
        .to_vec();
    desk.past_creation(
        &wallet_core::vector::WalletKeys::new(wallet_core::vector::SchemeId::Xmss, &first_key)
            .unwrap()
            .account,
    );
    let prepared = run(wallet_flows::vector::rotate(
        &desk.node,
        desk.payer.pubkey(),
        &wallet_core::vector::WalletKeys::new(SchemeId::Xmss, &first_key).unwrap(),
        &rotation,
    ))
    .unwrap();
    let paid = desk.sign(&prepared.wire, &[]).unwrap();
    desk.land_rotation(wallet, &rotation, &paid.wire);
    // The Wallets row takes the key it moved to: this device's own
    // signature moved it, so it comes in fresh.
    assert!(!desk.row_takes_the_move(wallet));
    rotation.next_key
}

fn phrase_index(desk: &Desk, wallet: wallet_core::WalletId) -> (u32, bool) {
    let phrase = desk
        .wallets
        .iter()
        .find(|w| w.id == wallet)
        .and_then(|w| w.vector_phrase())
        .unwrap();
    (phrase.index, phrase.restored)
}

#[test]
fn an_xmss_wallet_from_a_phrase_rotates_into_the_phrases_next_key() {
    let mut desk = Desk::new();
    let account = desk.add_xmss_phrase("Tree", PHRASE);
    let receiver = KeypairSigner::new_random().pubkey();
    let send = |desk: &mut Desk| {
        let adapted = desk.rebuild(
            account.address,
            vec![transfer(&account.address, &receiver, SOL / 8)],
        );
        let signed = desk.sign(&adapted.wire, &adapted.context).unwrap();
        desk.land(&signed.wire);
    };
    send(&mut desk);

    let next = rotate_and_land(&mut desk, account.wallet);
    assert_eq!(
        next,
        wallet_core::vector::phrase_key(PHRASE, SchemeId::Xmss, 1)
            .unwrap()
            .0
    );
    send(&mut desk);
    assert_eq!(phrase_index(&desk, account.wallet), (1, false));
    assert_eq!(desk.chain().balance(&receiver), SOL / 4);
}

#[test]
fn a_key_device_that_sees_only_the_nonce_of_its_landed_move_signs_nothing_until_shown_the_proof() {
    let mut desk = Desk::new();
    let account = desk.add_xmss_phrase("Tree", PHRASE);
    let receiver = KeypairSigner::new_random().pubkey();
    let send = |desk: &mut Desk| -> Result<(), String> {
        let adapted = desk.rebuild(
            account.address,
            vec![transfer(&account.address, &receiver, SOL / 8)],
        );
        let signed = desk.sign(&adapted.wire, &adapted.context)?;
        desk.land(&signed.wire);
        Ok(())
    };
    send(&mut desk).unwrap();

    // The rotation the key device signed lands, and the device is shown
    // only the nonce it left, as a transaction built online names it.
    let rotation = desk.sign_rotation(account.wallet);
    let first_key = wallet_core::vector::phrase_key(PHRASE, SchemeId::Xmss, 0)
        .unwrap()
        .0;
    desk.past_creation(
        &wallet_core::vector::WalletKeys::new(wallet_core::vector::SchemeId::Xmss, &first_key)
            .unwrap()
            .account,
    );
    let prepared = run(wallet_flows::vector::rotate(
        &desk.node,
        desk.payer.pubkey(),
        &wallet_core::vector::WalletKeys::new(SchemeId::Xmss, &first_key).unwrap(),
        &rotation,
    ))
    .unwrap();
    let paid = desk.sign(&prepared.wire, &[]).unwrap();
    desk.land_rotation(account.wallet, &rotation, &paid.wire);

    // Every copy that rotated at that nonce signed the same digest, so the
    // nonce cannot say whose signature landed: nothing is signed, and the
    // key is not taken.
    let refused = send(&mut desk).unwrap_err();
    assert!(refused.contains("moved to its next key"), "{refused}");
    assert!(refused.ends_with("Nothing was signed."), "{refused}");
    assert_eq!(phrase_index(&desk, account.wallet), (0, false));
    assert_eq!(desk.chain().balance(&receiver), SOL / 8);

    // A state scanned from a companion too old to show which signature
    // moved it: the key is taken, restored, and the person is told why.
    let state = desk.state_of(account.wallet, &account.account, |_| {});
    let adopted = desk.adopt_with(&state, None).unwrap();
    assert!(adopted.restored);
    assert_eq!(
        adopted.why,
        Some(wallet_core::vector::MoveUnproven::NotShown)
    );
    assert_eq!(phrase_index(&desk, account.wallet), (1, true));

    // Scanned again with the proof the node shows: the signature that
    // moved it was made here, so the key is this device's alone, with no
    // rotation, and it signs from its first leaf.
    let proof = desk.proof_of(account.wallet, &state).unwrap();
    let adopted = desk.adopt_with(&state, Some(&proof)).unwrap();
    assert!(!adopted.restored);
    assert_eq!(adopted.why, None);
    assert_eq!(phrase_index(&desk, account.wallet), (1, false));
    send(&mut desk).unwrap();
    assert_eq!(desk.chain().balance(&receiver), SOL / 4);

    // Once the new key signed, a proof of the move shows nothing: a copy
    // shown it now would not know who signed since.
    let after = desk.state_of(account.wallet, &account.account, |_| {});
    assert_eq!(after.leaf_floor, 1);
    assert_eq!(desk.proof_of(account.wallet, &after), None);
}

#[test]
fn a_move_another_copy_signed_comes_in_restored_on_the_device_that_did_not() {
    let mut desk = Desk::new();
    let account = desk.add_xmss_phrase("Tree", PHRASE);
    let receiver = KeypairSigner::new_random().pubkey();
    let adapted = desk.rebuild(
        account.address,
        vec![transfer(&account.address, &receiver, SOL / 8)],
    );
    let signed = desk.sign(&adapted.wire, &adapted.context).unwrap();
    desk.land(&signed.wire);
    // Another copy of the phrase rotates, and its rotation lands.
    let rotation = desk.sign_rotation(account.wallet);
    let first_key = wallet_core::vector::phrase_key(PHRASE, SchemeId::Xmss, 0)
        .unwrap()
        .0;
    desk.past_creation(
        &wallet_core::vector::WalletKeys::new(wallet_core::vector::SchemeId::Xmss, &first_key)
            .unwrap()
            .account,
    );
    let prepared = run(wallet_flows::vector::rotate(
        &desk.node,
        desk.payer.pubkey(),
        &wallet_core::vector::WalletKeys::new(SchemeId::Xmss, &first_key).unwrap(),
        &rotation,
    ))
    .unwrap();
    let paid = desk.sign(&prepared.wire, &[]).unwrap();
    desk.land_rotation(account.wallet, &rotation, &paid.wire);

    // This device is the other one: its marks never saw that signature.
    desk.leaf_marks = wallet_core::vector::LeafMarks::open(wallet_core::MemoryStore::new());
    let adopted = desk.install_rotation(account.wallet, &account.account);
    assert!(adopted.restored);
    assert_eq!(
        adopted.why,
        Some(wallet_core::vector::MoveUnproven::AnotherCopy)
    );
    assert_eq!(phrase_index(&desk, account.wallet), (1, true));
}

#[test]
fn a_wallet_restored_from_its_phrase_finds_its_key_and_rotates_at_the_last_leaf() {
    let mut desk = Desk::new();
    let account = desk.add_xmss_phrase("Tree", PHRASE);
    let receiver = KeypairSigner::new_random().pubkey();
    let send = |desk: &mut Desk| -> Result<(), String> {
        let adapted = desk.rebuild(
            account.address,
            vec![transfer(&account.address, &receiver, SOL / 8)],
        );
        let signed = desk.sign(&adapted.wire, &adapted.context)?;
        desk.land(&signed.wire);
        Ok(())
    };
    send(&mut desk).unwrap();
    rotate_and_land(&mut desk, account.wallet);
    send(&mut desk).unwrap();

    // The device is lost. Typed in again, the phrase holds key 0 and has
    // no idea which leaves the lost copy used: it signs nothing.
    desk.restore_from_phrase(account.wallet, PHRASE);
    assert_eq!(phrase_index(&desk, account.wallet), (0, true));
    let refused = send(&mut desk).unwrap_err();
    assert!(refused.contains("restored"), "{refused}");

    // The online device shows the account's state; the key it holds is the
    // phrase's key 1.
    let adopted = desk.adopt_state(account.wallet, &account.account);
    assert_eq!(adopted.index, Some(1));

    // One signature, at the last leaf of key 1, moves it to key 2. It is
    // kept: a QR lost on the way can be shown again, though the leaf it
    // used was the last.
    let rotation = desk.sign_rotation(account.wallet);
    assert_eq!(rotation.signed.len(), 1);
    assert_eq!(desk.sign_rotation(account.wallet), rotation);
    assert_eq!(
        u32::from_be_bytes(rotation.signed[0].signature[..4].try_into().unwrap()),
        wallet_core::vector::XMSS_LEAVES - 1
    );
    let first_key = wallet_core::vector::phrase_key(PHRASE, SchemeId::Xmss, 0)
        .unwrap()
        .0;
    desk.past_creation(
        &wallet_core::vector::WalletKeys::new(wallet_core::vector::SchemeId::Xmss, &first_key)
            .unwrap()
            .account,
    );
    let prepared = run(wallet_flows::vector::rotate(
        &desk.node,
        desk.payer.pubkey(),
        &wallet_core::vector::WalletKeys::new(SchemeId::Xmss, &first_key).unwrap(),
        &rotation,
    ))
    .unwrap();
    let paid = desk.sign(&prepared.wire, &[]).unwrap();
    desk.land_rotation(account.wallet, &rotation, &paid.wire);

    // The Wallets row sees the rotation landed, and the node shows this
    // device's own signature moved it: key 2 is installed, the wallet is
    // whole again, and the next transfer lands.
    assert!(!desk.row_takes_the_move(account.wallet));
    send(&mut desk).unwrap();
    assert_eq!(phrase_index(&desk, account.wallet), (2, false));
    assert_eq!(desk.chain().balance(&receiver), 3 * SOL / 8);
}

/// The leaf a rotation's signature was made with.
fn leaf_of(signed: &wallet_core::protocol::RotationSignature) -> u32 {
    u32::from_be_bytes(signed.signature[..4].try_into().unwrap())
}

#[test]
fn a_restored_wallet_beaten_to_the_nonce_signs_again_with_the_leaf_below() {
    use wallet_core::vector::{XMSS_LEAVES, XMSS_RECOVERY_LEAVES};

    let mut desk = Desk::new();
    let account = desk.add_xmss_phrase("Tree", PHRASE);
    let receiver = KeypairSigner::new_random().pubkey();
    let signed_transfer = |desk: &mut Desk| {
        let adapted = desk.rebuild(
            account.address,
            vec![transfer(&account.address, &receiver, SOL / 8)],
        );
        desk.sign(&adapted.wire, &adapted.context).unwrap().wire
    };
    let first = signed_transfer(&mut desk);
    desk.land(&first);
    // The last thing the device signed before it was lost never landed, and
    // whoever holds it can still land it.
    let held_back = signed_transfer(&mut desk);

    desk.restore_from_phrase(account.wallet, PHRASE);
    desk.adopt_state(account.wallet, &account.account);
    assert_eq!(
        desk.recovery_left(account.wallet),
        Some(XMSS_RECOVERY_LEAVES)
    );
    let first_try = desk.sign_rotation(account.wallet);
    assert_eq!(leaf_of(&first_try.signed[0]), XMSS_LEAVES - 1);
    assert_eq!(
        desk.recovery_left(account.wallet),
        Some(XMSS_RECOVERY_LEAVES - 1)
    );

    // The transfer that was held back lands first, and moves the nonce.
    desk.land(&held_back);
    let key = wallet_core::vector::phrase_key(PHRASE, SchemeId::Xmss, 0)
        .unwrap()
        .0;
    let rotate = |desk: &Desk, rotation: &wallet_core::protocol::KeyRotation| {
        desk.past_creation(
            &wallet_core::vector::WalletKeys::new(wallet_core::vector::SchemeId::Xmss, &key)
                .unwrap()
                .account,
        );
        run(wallet_flows::vector::rotate(
            &desk.node,
            desk.payer.pubkey(),
            &wallet_core::vector::WalletKeys::new(SchemeId::Xmss, &key).unwrap(),
            rotation,
        ))
    };
    let refused = rotate(&desk, &first_try).unwrap_err().to_string();
    assert!(
        refused.contains("nonces this account is not at"),
        "{refused}"
    );
    // Without the new state the device has nothing new to sign at: it
    // shows what it signed, and spends no leaf.
    assert_eq!(desk.sign_rotation(account.wallet), first_try);
    assert_eq!(
        desk.recovery_left(account.wallet),
        Some(XMSS_RECOVERY_LEAVES - 1)
    );

    // With it, the second attempt signs at the new nonce, one leaf down.
    desk.adopt_state(account.wallet, &account.account);
    let second_try = desk.sign_rotation(account.wallet);
    assert_eq!(second_try.signed.len(), 1);
    assert_ne!(second_try.signed[0].nonce, first_try.signed[0].nonce);
    assert_eq!(leaf_of(&second_try.signed[0]), XMSS_LEAVES - 2);
    assert_eq!(
        desk.recovery_left(account.wallet),
        Some(XMSS_RECOVERY_LEAVES - 2)
    );
    let prepared = rotate(&desk, &second_try).unwrap();
    let paid = desk.sign(&prepared.wire, &[]).unwrap();
    desk.land_rotation(account.wallet, &second_try, &paid.wire);

    // It landed, and the node shows this device's signature moved it: the
    // wallet is whole again, on the phrase's next key.
    assert!(!desk.row_takes_the_move(account.wallet));
    let after = signed_transfer(&mut desk);
    desk.land(&after);
    assert_eq!(phrase_index(&desk, account.wallet), (1, false));
    assert_eq!(desk.recovery_left(account.wallet), None);
    assert_eq!(desk.chain().balance(&receiver), 3 * SOL / 8);
}

#[test]
fn a_phrase_typed_in_twice_signs_the_same_rotation_and_not_a_second_one() {
    let mut desk = Desk::new();
    let account = desk.add_xmss_phrase("Tree", PHRASE);

    // Two devices restored from one phrase, neither knowing of the other,
    // shown the same state.
    desk.restore_from_phrase(account.wallet, PHRASE);
    desk.adopt_state(account.wallet, &account.account);
    let one = desk.sign_rotation(account.wallet);
    desk.restore_from_phrase(account.wallet, PHRASE);
    desk.adopt_state(account.wallet, &account.account);
    let other = desk.sign_rotation(account.wallet);

    // One leaf, one digest, one salt: the same bytes, so nobody who holds
    // both learns more than one of them says.
    assert_eq!(one, other);
    assert_eq!(
        leaf_of(&one.signed[0]),
        wallet_core::vector::XMSS_LEAVES - 1
    );
}

#[test]
fn a_restored_wallet_signs_no_more_than_the_leaves_kept_for_it() {
    use wallet_core::vector::XMSS_RECOVERY_LEAVES;

    let mut desk = Desk::new();
    let account = desk.add_xmss_phrase("Tree", PHRASE);
    // Each state it is told of, at another nonce, is another attempt, and
    // the fifth is refused.
    desk.restore_from_phrase(account.wallet, PHRASE);
    let mut leaves = Vec::new();
    for attempt in 0..XMSS_RECOVERY_LEAVES {
        desk.adopt_told_state(account.wallet, &account.account, [attempt as u8 + 1; 32]);
        let rotation = desk.sign_rotation(account.wallet);
        leaves.push(leaf_of(&rotation.signed[0]));
    }
    assert_eq!(leaves, [255, 254, 253, 252]);
    assert_eq!(desk.recovery_left(account.wallet), Some(0));
    desk.adopt_told_state(account.wallet, &account.account, [9; 32]);
    let refused = desk.try_sign_rotation(account.wallet).unwrap_err();
    assert!(
        refused.contains("every leaf kept for recovering"),
        "{refused}"
    );
    // And the phrase typed in a third time starts from the last leaf again,
    // which is why the row says to do that only once a rotation has landed.
}

/// What Rotate key signed online, where it was expected to sign.
fn signed_online(
    pressed: Result<wallet_core::vector::RotationFromRead, String>,
) -> wallet_core::protocol::KeyRotation {
    match pressed.unwrap() {
        wallet_core::vector::RotationFromRead::Signed(rotation) => rotation,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_restored_wallet_on_an_online_device_rotates_from_its_own_read_and_signs_again() {
    let mut desk = Desk::new();
    let account = desk.add_xmss_phrase("Tree", PHRASE);
    let receiver = KeypairSigner::new_random().pubkey();
    let send = |desk: &mut Desk| -> Result<(), String> {
        let adapted = desk.rebuild(
            account.address,
            vec![transfer(&account.address, &receiver, SOL / 8)],
        );
        let signed = desk.sign(&adapted.wire, &adapted.context)?;
        desk.land(&signed.wire);
        Ok(())
    };
    send(&mut desk).unwrap();

    // Typed in again on an online device, the only one there is. It signs
    // nothing, and says to press Rotate key rather than scan a state.
    desk.restore_from_phrase(account.wallet, PHRASE);
    let refused = send(&mut desk).unwrap_err();
    assert!(
        refused.contains("press Rotate key in its Settings"),
        "{refused}"
    );
    assert!(!refused.contains("scan"), "{refused}");
    // Rotate key with no read had no nonce to sign at: the dead end.
    let refused = desk.try_sign_rotation(account.wallet).unwrap_err();
    assert!(refused.contains("Scan its account state"), "{refused}");

    // Online, Rotate key reads the account itself, and signs once, at the
    // nonce it read, with the last leaf.
    let rotation = signed_online(desk.rotate_online(account.wallet));
    assert_eq!(rotation.signed.len(), 1);
    assert_eq!(rotation.signed[0].nonce, nonce_of(&desk, &account.account));
    assert_eq!(
        leaf_of(&rotation.signed[0]),
        wallet_core::vector::XMSS_LEAVES - 1
    );
    desk.send_rotation(account.wallet, &rotation).unwrap();

    // It landed against the program: the Wallets row installs the next
    // key, fresh, since the node shows this device signed the move; the
    // wallet is whole again, and its transfer lands.
    assert!(!desk.row_takes_the_move(account.wallet));
    send(&mut desk).unwrap();
    assert_eq!(phrase_index(&desk, account.wallet), (1, false));
    assert_eq!(desk.chain().balance(&receiver), SOL / 4);
}

#[test]
fn pressing_rotate_key_again_online_spends_an_attempt_only_once_the_nonce_moved_and_it_is_confirmed(
) {
    use wallet_core::vector::{XMSS_LEAVES, XMSS_RECOVERY_LEAVES};

    let mut desk = Desk::new();
    let account = desk.add_xmss_phrase("Tree", PHRASE);
    let receiver = KeypairSigner::new_random().pubkey();
    let signed_transfer = |desk: &mut Desk| {
        let adapted = desk.rebuild(
            account.address,
            vec![transfer(&account.address, &receiver, SOL / 8)],
        );
        desk.sign(&adapted.wire, &adapted.context).unwrap().wire
    };
    let first = signed_transfer(&mut desk);
    desk.land(&first);
    // Signed before the device was lost, and never sent.
    let held_back = signed_transfer(&mut desk);
    desk.restore_from_phrase(account.wallet, PHRASE);

    // Before it lands: the same signature, and no attempt spent.
    let first_try = signed_online(desk.rotate_online(account.wallet));
    assert_eq!(leaf_of(&first_try.signed[0]), XMSS_LEAVES - 1);
    assert_eq!(
        desk.recovery_left(account.wallet),
        Some(XMSS_RECOVERY_LEAVES - 1)
    );
    assert_eq!(signed_online(desk.rotate_online(account.wallet)), first_try);
    assert_eq!(
        desk.recovery_left(account.wallet),
        Some(XMSS_RECOVERY_LEAVES - 1)
    );

    // What was held back lands first and moves the nonce: the first try
    // can no longer land, and the next press reads the new nonce and signs
    // there with the leaf below.
    desk.land(&held_back);
    let refused = desk.send_rotation(account.wallet, &first_try).unwrap_err();
    assert!(
        refused.contains("nonces this account is not at"),
        "{refused}"
    );
    // Another attempt is not signed on a press alone: a node can say the
    // nonce moved when it did not.
    match desk.rotate_online(account.wallet).unwrap() {
        wallet_core::vector::RotationFromRead::Another(attempt) => {
            assert_eq!(attempt.earlier, Some(first_try.signed[0].nonce));
            assert_eq!(attempt.left, XMSS_RECOVERY_LEAVES - 1);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        desk.recovery_left(account.wallet),
        Some(XMSS_RECOVERY_LEAVES - 1)
    );
    let second_try = signed_online(desk.rotate_online_another(account.wallet));
    assert_eq!(second_try.signed.len(), 1);
    assert_ne!(second_try.signed[0].nonce, first_try.signed[0].nonce);
    assert_eq!(leaf_of(&second_try.signed[0]), XMSS_LEAVES - 2);
    assert_eq!(
        desk.recovery_left(account.wallet),
        Some(XMSS_RECOVERY_LEAVES - 2)
    );
    desk.send_rotation(account.wallet, &second_try).unwrap();

    // Pressed once more after it landed: the next key is installed and
    // nothing is signed, no third leaf kept for recovery either.
    assert_eq!(
        desk.rotate_online(account.wallet).unwrap(),
        wallet_core::vector::RotationFromRead::Landed {
            label: "Tree".into()
        }
    );
    let key_0 = wallet_core::vector::phrase_key(PHRASE, SchemeId::Xmss, 0)
        .unwrap()
        .0;
    assert_eq!(desk.leaf_marks.recovery_used(&account.account, &key_0), 2);
    assert_eq!(phrase_index(&desk, account.wallet), (1, false));
    assert_eq!(desk.recovery_left(account.wallet), None);
    let after = signed_transfer(&mut desk);
    desk.land(&after);
    assert_eq!(desk.chain().balance(&receiver), 3 * SOL / 8);
}

#[test]
fn a_restored_wallet_with_no_account_on_chain_is_initialized_first_then_rotates() {
    let mut desk = Desk::new();
    let mut wallet = wallet_core::WalletRecord::vector_from_phrase(
        "Tree",
        SchemeId::Xmss,
        PROGRAM_ID,
        PHRASE,
        true,
    )
    .unwrap();
    wallet.kind.set_fee_payer(Some(desk.wallets[0].id));
    let (id, account) = (wallet.id, wallet.vector_account().unwrap());
    let address = wallet_core::vector::system_pda(&account);
    desk.wallets.push(wallet);

    // Nothing to read: refused, saying what comes first, with nothing
    // signed or recorded.
    let refused = desk.rotate_online(id).unwrap_err();
    assert!(refused.contains("not initialized"), "{refused}");
    assert!(refused.contains("Initialize"), "{refused}");
    assert!(desk.leaf_marks.possible_nonces(&account).is_empty());
    assert_eq!(
        desk.recovery_left(id),
        Some(wallet_core::vector::XMSS_RECOVERY_LEAVES)
    );

    // Initialize is signed by the fee payer alone, so a restored wallet can
    // be initialized; then Rotate key goes on as for any other.
    desk.create_again(id);
    let rotation = signed_online(desk.rotate_online(id));
    desk.send_rotation(id, &rotation).unwrap();
    assert!(!desk.row_takes_the_move(id));
    let receiver = KeypairSigner::new_random().pubkey();
    let adapted = desk.rebuild(address, vec![transfer(&address, &receiver, SOL / 8)]);
    let signed = desk.sign(&adapted.wire, &adapted.context).unwrap();
    desk.land(&signed.wire);
    assert_eq!(phrase_index(&desk, id), (1, false));
    assert_eq!(desk.chain().balance(&receiver), SOL / 8);
}

#[test]
fn an_account_state_that_claims_more_leaves_than_a_key_has_is_not_taken() {
    let mut desk = Desk::new();
    let account = desk.add_xmss_phrase("Tree", PHRASE);
    let refused = desk
        .try_adopt(account.wallet, &account.account, |state| {
            state.leaf_floor = wallet_core::vector::XMSS_LEAVES + 1;
        })
        .unwrap_err();
    assert!(refused.contains("a key has only 256"), "{refused}");
    // Nothing was counted as used: it still signs, from its first leaf.
    let receiver = KeypairSigner::new_random().pubkey();
    let adapted = desk.rebuild(
        account.address,
        vec![transfer(&account.address, &receiver, SOL / 8)],
    );
    let signed = desk.sign(&adapted.wire, &adapted.context).unwrap();
    desk.land(&signed.wire);
}

#[test]
fn an_xmss_wallet_may_skip_a_leaf_and_cannot_reuse_a_lower_one() {
    let mut desk = Desk::new();
    let account = desk.add_xmss("Skip");
    desk.set_xmss_leaf(&account.account, 3);
    let receiver = KeypairSigner::new_random().pubkey();

    let adapted = desk.rebuild(
        account.address,
        vec![transfer(&account.address, &receiver, SOL / 8)],
    );
    assert_eq!(adapted.context[0].leaf_floor, 3);
    let signed = desk.sign(&adapted.wire, &adapted.context).unwrap();
    let landed = desk.land(&signed.wire);
    assert!(landed.compute_units > 0);
    assert_eq!(
        VectorAccount::parse(
            &PROGRAM_ID,
            &desk.chain().account(&account.account).unwrap()
        )
        .unwrap()
        .next_leaf(),
        Some(4)
    );

    // A signature made at leaf 0 while the chain wants 4 cannot land.
    desk.set_xmss_leaf(&account.account, 4);
    let stale = desk.rebuild(
        account.address,
        vec![transfer(&account.address, &receiver, SOL / 16)],
    );
    // Force leaf 0 into the Advance without updating the record past 4.
    let mut keys = wallet_core::vector::local_vector_keys(&desk.wallets);
    keys[0].leaf = Some(0);
    let ctx = AuthContext {
        vector: &stale.context,
    };
    // The transaction names leaf 4: a signature at leaf 0 is refused here,
    // before anything is signed. (The chain refuses one too: see
    // `vector::an_xmss_account_keeps_its_key_across_advances_...`.)
    let forged = wallet_core::relay::sign_vector_authorizations(&stale.wire, &keys, &ctx);
    assert!(
        matches!(
            forged,
            Err(wallet_core::SignError::Vector(
                wallet_core::vector::VectorError::NotReserved(_)
            ))
        ),
        "{forged:?}"
    );
}

#[test]
fn the_last_xmss_leaves_sign_only_a_rotation_and_rotation_resets_the_chain() {
    let mut desk = Desk::new();
    let account = desk.add_xmss("Last");
    // The last leaf a device that kept its key signs with: those after it
    // are kept for a wallet restored from its recovery phrase.
    desk.set_xmss_leaf(
        &account.account,
        wallet_core::vector::XMSS_RECOVERY_FROM - 1,
    );
    let receiver = KeypairSigner::new_random().pubkey();

    // Past the force-rotate threshold a transfer is refused, with a next
    // key prepared or not: only Rotate key's move is sent.
    for prepared in [false, true] {
        if prepared {
            desk.prepare_xmss_rotation(account.wallet);
        }
        let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            desk.rebuild(
                account.address,
                vec![transfer(&account.address, &receiver, SOL / 8)],
            )
        }));
        assert!(refused.is_err(), "next key prepared: {prepared}");
    }

    // Rotate key, pressed online: the device reads the account, signs the
    // move with one of the leaves left, and sends it.
    let rotation = match desk.rotate_online(account.wallet).unwrap() {
        wallet_core::vector::RotationFromRead::Signed(rotation) => rotation,
        other => panic!("{other:?}"),
    };
    desk.send_rotation(account.wallet, &rotation).unwrap();
    let read = VectorAccount::parse(
        &PROGRAM_ID,
        &desk.chain().account(&account.account).unwrap(),
    )
    .unwrap();
    assert_eq!(read.next_leaf(), Some(0));
    assert_eq!(read.current_key(), Some(rotation.next_key.as_slice()));

    // The new seed is installed once the chain holds its key, and the new
    // key signs from its own first leaf: the old key's marks do not carry
    // over.
    desk.install_rotation(account.wallet, &account.account);
    let wallet = desk
        .wallets
        .iter()
        .find(|w| w.id == account.wallet)
        .unwrap();
    assert!(wallet.vector_next_pubkey().is_none());
    let again = desk.rebuild(
        account.address,
        vec![transfer(&account.address, &receiver, SOL / 16)],
    );
    let signed = desk.sign(&again.wire, &again.context).unwrap();
    desk.land(&signed.wire);
    let read = VectorAccount::parse(
        &PROGRAM_ID,
        &desk.chain().account(&account.account).unwrap(),
    )
    .unwrap();
    assert_eq!(read.next_leaf(), Some(1));
    assert_eq!(desk.chain().balance(&receiver), SOL / 16);
}

#[test]
fn an_ed25519_and_a_falcon_account_sign_one_advance_together() {
    let mut desk = Desk::new();
    let ed = desk.add_vector("Ed", true);
    let falcon = desk.add_falcon("Falcon");
    let receiver = KeypairSigner::new_random().pubkey();

    let adapted = desk.rebuild(
        desk.payer.pubkey(),
        vec![
            transfer(&ed.address, &receiver, SOL / 8),
            transfer(&falcon.address, &receiver, SOL / 8),
        ],
    );
    let tx = decode_v1_transaction(&adapted.wire).unwrap();
    // A Verify for each, one Advance for both, then one Passthrough that
    // runs as both.
    let advance = wallet_core::vector::read_advance(&tx.native_instructions()).unwrap();
    assert_eq!(advance.verifies(), 0..2);
    assert_eq!(advance.index, 2);
    assert_eq!(tx.instructions[2].data[0], ADVANCE_DISCRIMINATOR);
    assert_eq!(tx.instructions.len(), 4);
    let schemes: Vec<_> = advance.signers.iter().map(|signer| signer.scheme).collect();
    assert_eq!(
        schemes,
        vec![Some(SchemeId::Ed25519), Some(SchemeId::Falcon512)]
    );

    let signed = desk.sign(&adapted.wire, &adapted.context).unwrap();
    assert_eq!((signed.authorizations, signed.signatures), (2, 1));
    let landed = desk.land(&signed.wire);
    println!(
        "Ed25519+Falcon-512 Advance: {} CU, {} bytes",
        landed.compute_units, landed.size
    );
    let added = SchemeId::Ed25519.advance_cu() + SchemeId::Falcon512.advance_cu() + PASSTHROUGH_CU;
    assert!(landed.compute_units < u64::from(added), "{landed:?}");
    assert_eq!(desk.chain().balance(&receiver), SOL / 4);
}

/// An initialized mint with no authorities.
fn mint_data(decimals: u8) -> Vec<u8> {
    let mut data = vec![0u8; 82];
    data[44] = decimals;
    data[45] = 1;
    data
}

/// An initialized token account of `mint` that `owner` controls.
fn token_data(mint: &Pubkey, owner: &Pubkey, amount: u64) -> Vec<u8> {
    let mut data = vec![0u8; 165];
    data[..32].copy_from_slice(mint.as_ref());
    data[32..64].copy_from_slice(owner.as_ref());
    data[64..72].copy_from_slice(&amount.to_le_bytes());
    data[108] = 1;
    data
}

/// The key `wallet` signs with now.
fn rotation_key(desk: &Desk, wallet: wallet_core::WalletId) -> Vec<u8> {
    wallet_core::vector::VectorSigner::from_record(&desk.wallets, wallet)
        .unwrap()
        .key()
}

#[test]
fn an_xmss_key_refuses_a_leaf_below_its_own_count_and_signs_once_rebuilt_for_its_floor() {
    let mut desk = Desk::new();
    let account = desk.add_xmss("Tree");
    let receiver = KeypairSigner::new_random().pubkey();
    let pay = |lamports| vec![transfer(&account.address, &receiver, lamports)];

    // Leaf 0 signs a first transaction, which never lands.
    let (wire, _) = run(compile_fresh(&desk.node, desk.payer.pubkey(), pay(SOL / 8))).unwrap();
    let first = desk.rebuild_from_chain(&wire);
    desk.sign(&first.wire, &first.context).unwrap();

    // An online device that does not hold the key names the chain's leaf,
    // 0, again: the key refuses it, and says which leaf to build for.
    let (wire, _) = run(compile_fresh(&desk.node, desk.payer.pubkey(), pay(SOL / 4))).unwrap();
    let second = desk.rebuild_from_chain(&wire);
    let refused = desk.sign(&second.wire, &second.context).unwrap_err();
    assert!(refused.contains("enter leaf 1"), "{refused}");
    // This device holds the key, so its own rebuild of the same request
    // names leaf 1 from its own count while the chain still says 0.
    let local = desk.rebuild_wire(&wire);
    assert_eq!(local.context[0].leaf_floor, 1);

    // The transaction on screen, built again for leaf 1 as the key asked,
    // signs and lands; the chain moves past it.
    let again = desk.rebuild_for_leaf(&second.wire, &second.context, &account.account, 1);
    assert_eq!(again.context[0].leaf_floor, 1);
    let signed = desk.sign(&again.wire, &again.context).unwrap();
    desk.land(&signed.wire);
    let read = VectorAccount::parse(
        &PROGRAM_ID,
        &desk.chain().account(&account.account).unwrap(),
    )
    .unwrap();
    assert_eq!(read.next_leaf(), Some(2));
    assert_eq!(desk.chain().balance(&receiver), SOL / 4);

    // This device holds the key, so its own rebuild starts past every leaf
    // it used, with no refusal first.
    let (wire, _) = run(compile_fresh(&desk.node, desk.payer.pubkey(), pay(SOL / 8))).unwrap();
    let third = desk.rebuild_wire(&wire);
    assert_eq!(third.context[0].leaf_floor, 2);
    let signed = desk.sign(&third.wire, &third.context).unwrap();
    desk.land(&signed.wire);
    assert_eq!(desk.chain().balance(&receiver), SOL / 4 + SOL / 8);
}
