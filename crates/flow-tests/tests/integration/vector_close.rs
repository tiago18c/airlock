//! Closing a Vector wallet for its rent, as `wallet_flows::vector::close`
//! builds it, against the deployed programs: the wallet is emptied by
//! Migrate, its account closed with the app's own signing path, and the rent
//! arrives. A close is refused while the wallet's address holds anything, in
//! the slot the account was created in, for an account that is not there and
//! for a receiver that is the wallet itself. An XMSS account closed and
//! created again signs no leaf it signed before.

use crate::support::vector::{run, Desk, HeldAccount};
use crate::support::SOL;
use crate::token_plan::{account_data, mint_data};
use solana_pubkey::Pubkey;
use std::collections::BTreeSet;
use wallet_core::vector::{SchemeId, VectorAccount, PROGRAM_ID};
use wallet_core::{
    decode_v1_transaction, signing_route, KeypairSigner, WalletId, WalletRecord, WalletSigner,
    TOKEN_PROGRAM_ID,
};
use wallet_flows::migrate;
use wallet_flows::vector::{close, close_ready, CloseAccount, CloseKeys};
use wallet_flows::FlowError;

/// An Ed25519 Vector wallet whose key is kept here.
fn ed25519(desk: &mut Desk, label: &str) -> HeldAccount {
    let made = desk.add_vector(label, true);
    HeldAccount {
        address: made.address,
        account: made.account,
        wallet: made.wallet,
    }
}

/// Give the wallet at `owner` a token account with 700 tokens in it.
fn give_tokens(desk: &Desk, owner: &Pubkey) -> Pubkey {
    let mut chain = desk.chain();
    let mint = KeypairSigner::new_random().pubkey();
    chain.plant(mint, TOKEN_PROGRAM_ID, mint_data(700));
    let account = KeypairSigner::new_random().pubkey();
    chain.plant(
        account,
        TOKEN_PROGRAM_ID,
        account_data(&mint, owner, 700, false),
    );
    account
}

/// The chain moves on a slot, past the one the accounts were created in.
fn next_slot(desk: &Desk, account: &Pubkey) {
    let created = read(desk, account).created;
    desk.chain().warp(created + 1);
}

fn read(desk: &Desk, account: &Pubkey) -> VectorAccount {
    VectorAccount::parse(&PROGRAM_ID, &desk.chain().account(account).unwrap()).unwrap()
}

/// Move everything the Vector wallet `held` holds to `to` with Migrate, as
/// the app does: each step read from the node, rebuilt for the account on
/// Sign, signed here and landed. A Winternitz key moves on after each.
/// Returns how many steps it took.
fn empty(desk: &mut Desk, held: &HeldAccount, to: Pubkey) -> usize {
    let route = signing_route(&desk.wallets, held.wallet).unwrap();
    let mut done = 0;
    loop {
        let now = desk.chain().now();
        let snap = run(migrate::read(&desk.node, &route, to, now)).unwrap();
        assert_eq!(snap.stakes_unread, None);
        let choices = migrate::default_choices(&route, &snap, &BTreeSet::new());
        let plan = migrate::plan(&route, &snap, &choices).unwrap();
        let Some((prepared, _)) =
            run(migrate::prepare(&desk.node, &route, &snap, &plan, done)).unwrap()
        else {
            return done;
        };
        assert!(done < 10, "the move does not finish");
        let adapted = desk.rebuild_wire(&prepared.wire);
        let signed = desk
            .sign(&adapted.wire, &adapted.context)
            .unwrap_or_else(|err| panic!("step {}: {err}", done + 1));
        desk.land(&signed.wire);
        moved_on(desk, held);
        done += 1;
    }
}

/// After a Winternitz account signs, its next key is installed and the one
/// after it made, as the Wallets row does.
fn moved_on(desk: &mut Desk, held: &HeldAccount) {
    let scheme = read(desk, &held.account).scheme;
    match scheme {
        SchemeId::Winternitz => desk.install_rotation(held.wallet, &held.account),
        SchemeId::Ed25519 | SchemeId::Falcon512 | SchemeId::MlDsa44 | SchemeId::Xmss => {}
    }
}

/// What the close flow builds for `wallet`, from what this device knows of it.
fn close_of(
    desk: &Desk,
    wallet: WalletId,
    receiver: Pubkey,
) -> Result<wallet_flows::Prepared, FlowError> {
    let route = signing_route(&desk.wallets, wallet).unwrap();
    let keys = CloseKeys::of(&desk.wallets, &desk.leaf_marks, wallet).unwrap();
    run(close(&desk.node, &route, &keys, receiver))
}

fn ready_of(desk: &Desk, wallet: WalletId) -> wallet_flows::vector::CloseReady {
    let route = signing_route(&desk.wallets, wallet).unwrap();
    run(close_ready(&desk.node, &route)).unwrap()
}

fn refusal(result: Result<wallet_flows::Prepared, FlowError>) -> String {
    match result {
        Err(FlowError::Refused(words)) => words,
        Err(other) => panic!("refused for another reason: {other}"),
        Ok(_) => panic!("a close was built"),
    }
}

#[test]
fn a_vector_wallet_of_each_scheme_is_emptied_closed_and_its_rent_arrives() {
    let mut desk = Desk::new();
    let wallets = [
        ed25519(&mut desk, "Ed25519"),
        desk.add_mldsa("ML-DSA-44"),
        desk.add_falcon("Falcon-512"),
        desk.add_xmss("XMSS"),
        desk.add_winternitz("Winternitz"),
    ];
    for held in &wallets {
        give_tokens(&desk, &held.address);
    }
    next_slot(&desk, &wallets[0].account);
    let to = KeypairSigner::new_random().pubkey();
    for held in &wallets {
        let scheme = read(&desk, &held.account).scheme;
        let before = ready_of(&desk, held.wallet);
        assert_eq!(
            (before.lamports, before.tokens.len()),
            (SOL, 1),
            "{scheme:?}"
        );
        assert!(before.refusal().is_some(), "{scheme:?}");

        let steps = empty(&mut desk, held, to);
        assert!(steps >= 1, "{scheme:?}");
        assert!(desk.chain().account(&held.address).is_none(), "{scheme:?}");
        let ready = ready_of(&desk, held.wallet);
        assert!(ready.is_empty(), "{scheme:?}: {ready:?}");
        let rent = desk.chain().balance(&held.account);
        assert_eq!(ready.state, CloseAccount::Open { rent }, "{scheme:?}");
        assert_eq!(ready.refusal(), None, "{scheme:?}");

        let receiver = KeypairSigner::new_random().pubkey();
        let made = close_of(&desk, held.wallet, receiver)
            .unwrap_or_else(|err| panic!("{scheme:?}: {err}"));
        let limit = decode_v1_transaction(&made.wire)
            .unwrap()
            .budget
            .compute_unit_limit
            .unwrap();
        let signed = desk
            .sign(&made.wire, &[])
            .unwrap_or_else(|err| panic!("{scheme:?}: {err}"));
        assert_eq!(signed.authorizations, 1, "{scheme:?}");
        let landed = desk.land(&signed.wire);
        println!(
            "Close of a {scheme:?} account: {} CU of {limit} asked, {} bytes",
            landed.compute_units, landed.size
        );
        assert!(landed.compute_units <= u64::from(limit), "{scheme:?}");
        assert!(desk.chain().account(&held.account).is_none(), "{scheme:?}");
        assert_eq!(desk.chain().balance(&receiver), rent, "{scheme:?}");
        assert_eq!(
            ready_of(&desk, held.wallet).state,
            CloseAccount::Missing,
            "{scheme:?}"
        );
    }
}

#[test]
fn a_close_is_refused_while_anything_is_left_or_in_the_slot_the_account_was_made() {
    let mut desk = Desk::new();
    let held = ed25519(&mut desk, "Left");
    let receiver = KeypairSigner::new_random().pubkey();

    // In the slot it was created, with its SOL still there: both are said.
    let words = refusal(close_of(&desk, held.wallet, receiver));
    assert!(words.contains("a later one"), "{words}");
    assert!(words.contains("still holds 1 SOL"), "{words}");

    // Emptied of SOL, still in that slot.
    desk.chain().remove(&held.address);
    let words = refusal(close_of(&desk, held.wallet, receiver));
    assert!(words.contains("a later one"), "{words}");
    assert!(!words.contains("still holds"), "{words}");

    // A slot later, a token account is left.
    next_slot(&desk, &held.account);
    let token = give_tokens(&desk, &held.address);
    let words = refusal(close_of(&desk, held.wallet, receiver));
    assert!(
        words.contains("still holds 1 token account") && !words.contains("a later one"),
        "{words}"
    );
    assert_eq!(ready_of(&desk, held.wallet).tokens[0].address, token);

    // SOL is back at the address.
    desk.chain().remove(&token);
    desk.chain().fund(&held.address, SOL / 100);
    let words = refusal(close_of(&desk, held.wallet, receiver));
    assert!(words.contains("still holds 0.01 SOL"), "{words}");

    // Emptied, the rent cannot go to the wallet's address or its account.
    desk.chain().remove(&held.address);
    for itself in [held.address, held.account] {
        let words = refusal(close_of(&desk, held.wallet, itself));
        assert!(words.contains("Choose another address"), "{words}");
    }
    let made = close_of(&desk, held.wallet, receiver).unwrap();
    let signed = desk.sign(&made.wire, &[]).unwrap();
    desk.land(&signed.wire);

    // Gone, it cannot be closed again.
    let words = refusal(close_of(&desk, held.wallet, receiver));
    assert!(words.contains("not on this cluster"), "{words}");
}

#[test]
fn a_wallet_whose_account_was_never_created_is_not_closed() {
    let mut desk = Desk::new();
    let (key, secret) = wallet_core::vector::new_held_key(SchemeId::Ed25519);
    let mut wallet = WalletRecord::vector(
        "Never",
        SchemeId::Ed25519,
        PROGRAM_ID,
        key,
        wallet_core::Authority::Held {
            secret: wallet_core::SecretBytes(secret),
            next_leaf: 0,
        },
    );
    wallet.kind.set_fee_payer(Some(desk.wallets[0].id));
    let id = wallet.id;
    desk.wallets.push(wallet);
    assert_eq!(ready_of(&desk, id).state, CloseAccount::Missing);
    let receiver = KeypairSigner::new_random().pubkey();
    let words = refusal(close_of(&desk, id, receiver));
    assert!(words.contains("not on this cluster"), "{words}");
}

#[test]
fn an_xmss_wallet_closed_and_created_again_signs_no_leaf_it_used_before() {
    let mut desk = Desk::new();
    let held = desk.add_xmss("Again");
    next_slot(&desk, &held.account);
    let to = KeypairSigner::new_random().pubkey();
    empty(&mut desk, &held, to);
    let made = close_of(&desk, held.wallet, to).unwrap();
    let signed = desk.sign(&made.wire, &[]).unwrap();
    desk.land(&signed.wire);
    let used = CloseKeys::of(&desk.wallets, &desk.leaf_marks, held.wallet)
        .unwrap()
        .own_floor
        .expect("the device counts the leaves it signed with")
        .1;
    assert!(used >= 2, "{used}");

    // Anyone creates it again: the chain's next leaf is 0 once more.
    desk.create_again(held.wallet);
    assert_eq!(read(&desk, &held.account).next_leaf(), Some(0));
    next_slot(&desk, &held.account);

    // Built from the chain's leaf alone, it is one the device signed with:
    // the device refuses it.
    let route = signing_route(&desk.wallets, held.wallet).unwrap();
    let mut keys = CloseKeys::of(&desk.wallets, &desk.leaf_marks, held.wallet).unwrap();
    keys.own_floor = None;
    desk.chain().remove(&held.address);
    let from_chain = run(close(&desk.node, &route, &keys, to)).unwrap();
    assert!(desk.sign(&from_chain.wire, &[]).is_err());

    // Built with the device's count, as the flow does, it signs a leaf past
    // every one used, and lands.
    let made = close_of(&desk, held.wallet, to).unwrap();
    let signed = desk.sign(&made.wire, &[]).unwrap();
    desk.land(&signed.wire);
    assert!(desk.chain().account(&held.account).is_none());
    let after = CloseKeys::of(&desk.wallets, &desk.leaf_marks, held.wallet)
        .unwrap()
        .own_floor
        .unwrap()
        .1;
    assert!(after > used, "{after} after {used}");
}
