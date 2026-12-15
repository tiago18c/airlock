//! An account's XMSS wallet as it is added, against the deployed program:
//! the chain is read first, a key in use there, or an account another
//! device set up, comes in restored with no question, and otherwise the
//! person's answer decides, checked against the chain again as they give
//! it. Either way the wallet ends up holding the key number its account
//! holds. Then Rotate key online, against a node that moves or lies.

use crate::support::vector::{Desk, HeldAccount};
use crate::support::SOL;
use solana_pubkey::Pubkey;
use wallet_core::vector::{
    phrase_key, RotationFromRead, SchemeId, XmssArrival, XmssSeen, XmssUse, HEADER_LEN,
    XMSS_LEAVES, XMSS_RECOVERY_FROM, XMSS_RECOVERY_LEAVES,
};
use wallet_core::{Instruction, KeypairSigner, WalletId, WalletSigner};

const PHRASE: &str = "legal winner thank year wave sausage worth useful legal winner thank yellow";

fn transfer(from: &Pubkey, to: &Pubkey, lamports: u64) -> Instruction {
    solana_system_interface::instruction::transfer(from, to, lamports)
}

/// Send `SOL / 8` from `account`'s address to `to`, signed here.
fn send(desk: &mut Desk, account: &HeldAccount, to: &Pubkey) -> Result<(), String> {
    let adapted = desk.rebuild(
        account.address,
        vec![transfer(&account.address, to, SOL / 8)],
    );
    let signed = desk.sign(&adapted.wire, &adapted.context)?;
    desk.land(&signed.wire);
    Ok(())
}

/// The key number the wallet holds, and whether it is restored.
fn phrase_index(desk: &Desk, wallet: WalletId) -> (u32, bool) {
    let phrase = desk
        .wallets
        .iter()
        .find(|w| w.id == wallet)
        .and_then(|w| w.vector_phrase())
        .unwrap();
    (phrase.index, phrase.restored)
}

/// Rotate key, pressed online, sent and landed, and the key it moved to
/// taken as the Wallets row takes it. Answers that key.
fn rotate(desk: &mut Desk, wallet: WalletId) -> Vec<u8> {
    let rotation = match desk.rotate_online(wallet).unwrap() {
        wallet_core::vector::RotationFromRead::Signed(rotation) => rotation,
        other => panic!("{other:?}"),
    };
    let paid = desk.send_rotation(wallet, &rotation).unwrap();
    desk.land(&paid);
    desk.row_takes_the_move(wallet);
    rotation.next_key
}

fn key(number: u32) -> Vec<u8> {
    phrase_key(PHRASE, SchemeId::Xmss, number).unwrap().0
}

#[test]
fn typed_in_words_answered_never_signed_elsewhere_sign_a_transfer_with_no_rotation() {
    let mut desk = Desk::new();
    let seed = desk.add_account("Typed", PHRASE, false);
    // Nothing on chain: the chain was read, showed no use, and could not
    // prove there was none, so the person is asked.
    let (arrival, wallet) = desk.add_account_xmss(seed, 0, Some(false));
    assert_eq!(arrival, XmssArrival::Ask(XmssSeen::NoAccount));
    assert_eq!(phrase_index(&desk, wallet), (0, false));

    let account = desk.initialize_xmss(wallet);
    let receiver = KeypairSigner::new_random().pubkey();
    send(&mut desk, &account, &receiver).unwrap();
    send(&mut desk, &account, &receiver).unwrap();
    assert_eq!(desk.chain().balance(&receiver), SOL / 4);
    assert_eq!(phrase_index(&desk, wallet), (0, false));
}

#[test]
fn typed_in_words_answered_yes_or_not_sure_rotate_before_they_sign() {
    let mut desk = Desk::new();
    let seed = desk.add_account("Typed", PHRASE, false);
    let (arrival, wallet) = desk.add_account_xmss(seed, 0, Some(true));
    assert_eq!(arrival, XmssArrival::Ask(XmssSeen::NoAccount));
    assert_eq!(phrase_index(&desk, wallet), (0, true));

    let account = desk.initialize_xmss(wallet);
    let receiver = KeypairSigner::new_random().pubkey();
    let refused = send(&mut desk, &account, &receiver).unwrap_err();
    assert!(refused.contains("restored"), "{refused}");

    // One rotation, at the last leaf, and it signs from the next key.
    assert_eq!(rotate(&mut desk, wallet), key(1));
    send(&mut desk, &account, &receiver).unwrap();
    assert_eq!(phrase_index(&desk, wallet), (1, false));
    assert_eq!(desk.chain().balance(&receiver), SOL / 8);
}

#[test]
fn typed_in_words_whose_first_key_signed_come_in_restored_with_no_question() {
    let mut desk = Desk::new();
    let made = desk.add_account("Made", PHRASE, true);
    // Words made here are asked about too: they may be elsewhere.
    let (arrival, wallet) = desk.add_account_xmss(made, 0, Some(false));
    assert_eq!(arrival, XmssArrival::Ask(XmssSeen::NoAccount));
    let account = desk.initialize_xmss(wallet);
    let receiver = KeypairSigner::new_random().pubkey();
    send(&mut desk, &account, &receiver).unwrap();

    // The device is lost; its words are typed into another one.
    desk.lose_account(made);
    let typed = desk.add_account("Typed", PHRASE, false);
    let (arrival, wallet) = desk.add_account_xmss(typed, 0, None);
    assert_eq!(
        arrival,
        XmssArrival::Restored(XmssUse::Signed { next_leaf: 1 })
    );
    assert_eq!(phrase_index(&desk, wallet), (0, true));
    let refused = send(&mut desk, &account, &receiver).unwrap_err();
    assert!(refused.contains("restored"), "{refused}");
    rotate(&mut desk, wallet);
    send(&mut desk, &account, &receiver).unwrap();
    assert_eq!(phrase_index(&desk, wallet), (1, false));
}

#[test]
fn an_account_rotated_twice_elsewhere_comes_in_at_key_two_and_its_rotation_to_key_three_lands() {
    // The device that made the words rotates the account twice.
    let mut desk = Desk::new();
    let made = desk.add_account("Made", PHRASE, true);
    let (_, wallet) = desk.add_account_xmss(made, 0, Some(false));
    let account = desk.initialize_xmss(wallet);
    let receiver = KeypairSigner::new_random().pubkey();
    send(&mut desk, &account, &receiver).unwrap();
    assert_eq!(rotate(&mut desk, wallet), key(1));
    send(&mut desk, &account, &receiver).unwrap();
    assert_eq!(rotate(&mut desk, wallet), key(2));

    // Its words typed into a second device: nobody says how many times it
    // rotated. The chain shows a later key, so it comes in restored with no
    // question, and taking the chain's state finds that key among the
    // phrase's: key number 2.
    desk.lose_account(made);
    let typed = desk.add_account("Typed", PHRASE, false);
    let (arrival, wallet) = desk.add_account_xmss(typed, 0, None);
    assert_eq!(arrival, XmssArrival::Restored(XmssUse::Rotated));
    assert_eq!(phrase_index(&desk, wallet), (2, true));
    let refused = send(&mut desk, &account, &receiver).unwrap_err();
    assert!(refused.contains("restored"), "{refused}");

    // Rotate key moves it to key number 3, at key 2's last leaf.
    let rotation = match desk.rotate_online(wallet).unwrap() {
        wallet_core::vector::RotationFromRead::Signed(rotation) => rotation,
        other => panic!("{other:?}"),
    };
    assert_eq!(rotation.next_key, key(3));
    assert_eq!(
        u32::from_be_bytes(rotation.signed[0].signature[..4].try_into().unwrap()),
        XMSS_LEAVES - 1
    );
    let paid = desk.send_rotation(wallet, &rotation).unwrap();
    desk.land(&paid);
    // Its own signature moved it: the row shows that, and it is fresh.
    assert!(!desk.row_takes_the_move(wallet));
    send(&mut desk, &account, &receiver).unwrap();
    assert_eq!(phrase_index(&desk, wallet), (3, false));
    assert_eq!(desk.chain().balance(&receiver), 3 * SOL / 8);
}

#[test]
fn an_account_another_device_set_up_comes_in_restored_with_no_question() {
    // Device A made the words, added its XMSS wallet fresh and set the
    // account up: no signature of the key, so the chain shows key 0 with
    // every leaf left. The words typed in here must not come in fresh too.
    let mut desk = Desk::new();
    let (account, address) = desk.set_up_elsewhere(&key(0));
    let typed = desk.add_account("Typed", PHRASE, false);
    let (arrival, wallet) = desk.add_account_xmss(typed, 0, None);
    assert_eq!(arrival, XmssArrival::Restored(XmssUse::SetUpElsewhere));
    assert_eq!(phrase_index(&desk, wallet), (0, true));
    // Not a dead end: one rotation, and it signs.
    let held = HeldAccount {
        address,
        account,
        wallet,
    };
    let receiver = KeypairSigner::new_random().pubkey();
    assert!(send(&mut desk, &held, &receiver)
        .unwrap_err()
        .contains("restored"));
    assert_eq!(rotate(&mut desk, wallet), key(1));
    send(&mut desk, &held, &receiver).unwrap();
    assert_eq!(phrase_index(&desk, wallet), (1, false));
}

#[test]
fn the_chain_is_read_again_as_the_person_answers() {
    // Nothing on chain as the question opens; while it is read, another
    // device sets the account up. "No" does not add it fresh.
    let mut desk = Desk::new();
    let typed = desk.add_account("Typed", PHRASE, false);
    let (arrival, wallet) = desk.add_account_xmss_while(typed, 0, Some(false), |desk| {
        desk.set_up_elsewhere(&key(0));
    });
    assert_eq!(arrival, XmssArrival::Ask(XmssSeen::NoAccount));
    assert_eq!(phrase_index(&desk, wallet), (0, true));
}

#[test]
fn a_wallet_added_again_where_another_copy_signed_more_comes_in_restored() {
    let mut desk = Desk::new();
    let made = desk.add_account("Made", PHRASE, true);
    let (arrival, wallet) = desk.add_account_xmss(made, 0, Some(false));
    assert_eq!(arrival, XmssArrival::Ask(XmssSeen::NoAccount));
    let account = desk.initialize_xmss(wallet);
    let receiver = KeypairSigner::new_random().pubkey();
    send(&mut desk, &account, &receiver).unwrap();

    // Removed and added again: its marks cover what the chain shows, and
    // this device set the account up, so the person is asked, told so, and
    // their No adds it fresh, from leaf 1.
    desk.wallets.retain(|w| w.id != wallet);
    let (arrival, wallet) = desk.add_account_xmss(made, 0, Some(false));
    assert_eq!(arrival, XmssArrival::Ask(XmssSeen::SetUpHere));
    assert_eq!(
        desk.leaf_marks.next_leaf(&account.account, &key(0)),
        Some(1)
    );
    let again = HeldAccount { wallet, ..account };
    send(&mut desk, &again, &receiver).unwrap();

    // A copy elsewhere used leaves this device did not: added again now,
    // it comes in restored, and its rotation signs at the last leaf, far
    // from any a fresh copy uses.
    set_floor(&desk, &account.account, 7);
    desk.wallets.retain(|w| w.id != wallet);
    let (arrival, wallet) = desk.add_account_xmss(made, 0, None);
    assert_eq!(
        arrival,
        XmssArrival::Restored(XmssUse::Signed { next_leaf: 7 })
    );
    let rotation = signed(desk.rotate_online(wallet));
    assert_eq!(leaf(&rotation), XMSS_LEAVES - 1);
}

#[test]
fn a_node_that_moves_the_nonce_spends_no_attempt_without_a_yes() {
    let (mut desk, account) = restored_and_set_up();
    let first = signed(desk.rotate_online(account.wallet));
    assert_eq!(leaf(&first), XMSS_LEAVES - 1);
    assert_eq!(
        desk.recovery_left(account.wallet),
        Some(XMSS_RECOVERY_LEAVES - 1)
    );
    // The node says the account moved, again and again. Each press asks.
    for lie in [[1u8; 32], [2; 32], [3; 32], [4; 32]] {
        set_nonce(&desk, &account.account, lie);
        match desk.rotate_online(account.wallet).unwrap() {
            RotationFromRead::Another(attempt) => {
                assert_eq!(attempt.earlier, Some(first.signed[0].nonce));
                assert_eq!(attempt.now, lie);
                assert_eq!(attempt.left, XMSS_RECOVERY_LEAVES - 1);
            }
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(
        desk.recovery_left(account.wallet),
        Some(XMSS_RECOVERY_LEAVES - 1)
    );
    // Back where it was signed: sending the earlier one again is the same
    // signature, and nothing is spent.
    set_nonce(&desk, &account.account, first.signed[0].nonce);
    assert_eq!(signed(desk.rotate_online(account.wallet)), first);
    // Confirmed, at a nonce that moved: the leaf below.
    set_nonce(&desk, &account.account, [5; 32]);
    let second = signed(desk.rotate_online_another(account.wallet));
    assert_eq!(leaf(&second), XMSS_LEAVES - 2);
    assert_eq!(
        desk.recovery_left(account.wallet),
        Some(XMSS_RECOVERY_LEAVES - 2)
    );
}

#[test]
fn reads_that_disagree_sign_nothing() {
    let (mut desk, account) = restored_and_set_up();
    let target = account.account;
    // Pressed, and confirmed: whatever was confirmed, reads that disagree
    // are not taken.
    let confirmed = wallet_core::vector::AnotherAttempt {
        label: "Typed · XMSS".into(),
        earlier: None,
        now: [9; 32],
        key: key(0),
        floor: 0,
        other_key: false,
        left: XMSS_RECOVERY_LEAVES,
    };
    for (confirmed, moved) in [(None, 9), (Some(&confirmed), 10)] {
        let refused = desk
            .rotate_online_as(account.wallet, confirmed, |chain| {
                chain.patch_data(&target, |data| data[..32].fill(moved));
            })
            .unwrap_err();
        assert!(
            refused.contains("two different answers for this account"),
            "{refused}"
        );
        assert!(refused.contains("its nonce"), "{refused}");
        assert_eq!(
            desk.recovery_left(account.wallet),
            Some(XMSS_RECOVERY_LEAVES)
        );
    }
    let refused = desk
        .rotate_online_as(account.wallet, None, |chain| {
            chain.patch_data(&target, |data| {
                let end = HEADER_LEN + SchemeId::Xmss.identity_len();
                data[end - 4..end].copy_from_slice(&3u32.to_le_bytes());
            });
        })
        .unwrap_err();
    assert!(refused.contains("the leaves used"), "{refused}");
    assert_eq!(
        desk.recovery_left(account.wallet),
        Some(XMSS_RECOVERY_LEAVES)
    );
}

#[test]
fn a_floor_among_the_recovery_leaves_is_refused_and_takes_nothing() {
    let (mut desk, account) = restored_and_set_up();
    for floor in [XMSS_RECOVERY_FROM, XMSS_LEAVES] {
        set_floor(&desk, &account.account, floor);
        let refused = desk.rotate_online(account.wallet).unwrap_err();
        assert!(refused.contains(&format!("leaf {floor}")), "{refused}");
        assert!(refused.contains("Nothing was taken"), "{refused}");
        assert_eq!(
            desk.recovery_left(account.wallet),
            Some(XMSS_RECOVERY_LEAVES)
        );
    }
    // A node that is right again: the first attempt, at the last leaf.
    set_floor(&desk, &account.account, 0);
    let rotation = signed(desk.rotate_online(account.wallet));
    assert_eq!(leaf(&rotation), XMSS_LEAVES - 1);
    let paid = desk.send_rotation(account.wallet, &rotation).unwrap();
    desk.land(&paid);
    desk.row_takes_the_move(account.wallet);
    let receiver = KeypairSigner::new_random().pubkey();
    send(&mut desk, &account, &receiver).unwrap();
}

/// Typed-in words answered "Yes, or not sure", and their account set up.
fn restored_and_set_up() -> (Desk, HeldAccount) {
    let mut desk = Desk::new();
    let typed = desk.add_account("Typed", PHRASE, false);
    let (_, wallet) = desk.add_account_xmss(typed, 0, Some(true));
    let account = desk.initialize_xmss(wallet);
    (desk, account)
}

fn signed(pressed: Result<RotationFromRead, String>) -> wallet_core::protocol::KeyRotation {
    match pressed.unwrap() {
        RotationFromRead::Signed(rotation) => rotation,
        other => panic!("{other:?}"),
    }
}

fn leaf(rotation: &wallet_core::protocol::KeyRotation) -> u32 {
    u32::from_be_bytes(rotation.signed[0].signature[..4].try_into().unwrap())
}

/// What the node says of the account's nonce, made up.
fn set_nonce(desk: &Desk, account: &Pubkey, nonce: [u8; 32]) {
    desk.chain()
        .patch_data(account, |data| data[..32].copy_from_slice(&nonce));
}

/// What the node says is the lowest leaf left, made up.
fn set_floor(desk: &Desk, account: &Pubkey, floor: u32) {
    desk.chain().patch_data(account, |data| {
        let end = HEADER_LEN + SchemeId::Xmss.identity_len();
        data[end - 4..end].copy_from_slice(&floor.to_le_bytes());
    });
}
