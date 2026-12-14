//! An account's XMSS wallet as it is added, against the deployed program:
//! the chain is read first, a key in use there comes in restored with no
//! question, and otherwise the person's answer decides. Either way the
//! wallet ends up holding the key number its account holds.

use crate::support::vector::{Desk, HeldAccount};
use crate::support::SOL;
use solana_pubkey::Pubkey;
use wallet_core::vector::{phrase_key, SchemeId, XmssArrival, XmssUse, XMSS_LEAVES};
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

/// Rotate key, pressed online, sent and landed. Answers the key it moved to.
fn rotate(desk: &mut Desk, wallet: WalletId) -> Vec<u8> {
    let rotation = match desk.rotate_online(wallet).unwrap() {
        wallet_core::vector::RotationFromRead::Signed(rotation) => rotation,
        other => panic!("{other:?}"),
    };
    let paid = desk.send_rotation(wallet, &rotation).unwrap();
    desk.land(&paid);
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
    assert_eq!(arrival, XmssArrival::Ask { checked: true });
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
    assert_eq!(arrival, XmssArrival::Ask { checked: true });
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
    let (arrival, wallet) = desk.add_account_xmss(made, 0, None);
    assert_eq!(arrival, XmssArrival::Fresh);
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
    let (_, wallet) = desk.add_account_xmss(made, 0, None);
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
    send(&mut desk, &account, &receiver).unwrap();
    assert_eq!(phrase_index(&desk, wallet), (3, false));
    assert_eq!(desk.chain().balance(&receiver), 3 * SOL / 8);
}
