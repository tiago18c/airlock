//! Tests of how an account's XMSS wallet comes in: fresh, restored, or
//! asked about.

use super::arrival::{
    decide_xmss_arrival, xmss_account, xmss_arrival, XmssArrival, XmssChain, XmssFacts, XmssSeen,
    XmssUse,
};
use super::leaves::LeafMarks;
use crate::keys::derive::Bip39Seed;
use crate::wallets::seeds::SeedKind;
use crate::wallets::vault::VaultData;
use crate::wallets::vector::{SchemeId, VectorError, WalletAccount};
use wallet_vault::MemoryStore;

const PHRASE: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon art";

const XMSS: SeedKind = SeedKind::Vector {
    scheme: SchemeId::Xmss,
};

fn facts(made_here: bool, opened_before: bool, own_mark: Option<u32>) -> XmssFacts {
    XmssFacts {
        made_here,
        opened_before,
        own_mark,
        set_up_here: false,
    }
}

/// The same facts, with the account set up from this device.
fn set_up(facts: XmssFacts) -> XmssFacts {
    XmssFacts {
        set_up_here: true,
        ..facts
    }
}

fn holds(first: bool, next_leaf: u32) -> XmssChain {
    XmssChain::Holds { first, next_leaf }
}

/// Every chain a read can give, with a used first key both under and over
/// the marks `MARKS` holds.
fn chains() -> Vec<XmssChain> {
    vec![
        XmssChain::Unread,
        XmssChain::Absent,
        XmssChain::Unfinished,
        XmssChain::Unusable,
        holds(true, 0),
        holds(true, 3),
        holds(true, 9),
        holds(false, 0),
        holds(false, 4),
        XmssChain::Moved,
    ]
}

const MARKS: [Option<u32>; 4] = [None, Some(0), Some(3), Some(5)];

/// The rule each combination follows, written out once more, apart from
/// the code that applies it.
fn expected(facts: XmssFacts, chain: &XmssChain) -> XmssArrival {
    // The chain shows use this device's marks do not account for.
    if *chain == XmssChain::Moved {
        return XmssArrival::Restored(XmssUse::Moved);
    }
    if let XmssChain::Holds { first, next_leaf } = *chain {
        if !first {
            return XmssArrival::Restored(XmssUse::Rotated);
        }
        let covered = facts.own_mark.unwrap_or(0) >= next_leaf && facts.own_mark.is_some();
        if next_leaf > 0 && !covered {
            return XmssArrival::Restored(XmssUse::Signed { next_leaf });
        }
    }
    // An account there that another device set up.
    let there = matches!(chain, XmssChain::Holds { .. } | XmssChain::Unfinished);
    if there && !facts.set_up_here {
        return XmssArrival::Restored(XmssUse::SetUpElsewhere);
    }
    // Words made here, added for the first time: no other copy from here.
    if facts.made_here && !facts.opened_before {
        return XmssArrival::Fresh;
    }
    // Added here before from words made here, with its marks still here.
    if facts.made_here && facts.own_mark.is_some() {
        return XmssArrival::Fresh;
    }
    XmssArrival::Ask(match chain {
        XmssChain::Unread => XmssSeen::Unread,
        XmssChain::Absent => XmssSeen::NoAccount,
        XmssChain::Unusable => XmssSeen::Unusable,
        _ => XmssSeen::SetUpHere,
    })
}

#[test]
fn every_combination_comes_in_as_the_rule_says() {
    let mut seen = Vec::new();
    for made_here in [false, true] {
        for opened_before in [false, true] {
            for own_mark in MARKS {
                for set_up_here in [false, true] {
                    for chain in chains() {
                        let facts = XmssFacts {
                            set_up_here,
                            ..facts(made_here, opened_before, own_mark)
                        };
                        let got = decide_xmss_arrival(facts, &chain);
                        assert_eq!(got, expected(facts, &chain), "{facts:?} {chain:?}");
                        seen.push(got);
                    }
                }
            }
        }
    }
    // Each answer is reached by some combination.
    for answer in [
        XmssArrival::Fresh,
        XmssArrival::Restored(XmssUse::Moved),
        XmssArrival::Restored(XmssUse::Rotated),
        XmssArrival::Restored(XmssUse::Signed { next_leaf: 9 }),
        XmssArrival::Restored(XmssUse::SetUpElsewhere),
        XmssArrival::Ask(XmssSeen::Unread),
        XmssArrival::Ask(XmssSeen::NoAccount),
        XmssArrival::Ask(XmssSeen::Unusable),
        XmssArrival::Ask(XmssSeen::SetUpHere),
    ] {
        assert!(seen.contains(&answer), "{answer:?}");
    }
}

#[test]
fn words_made_here_come_in_fresh_the_first_time_unless_the_chain_shows_another_copy() {
    let made = facts(true, false, None);
    for chain in [XmssChain::Unread, XmssChain::Absent, XmssChain::Unusable] {
        assert_eq!(
            decide_xmss_arrival(made, &chain),
            XmssArrival::Fresh,
            "{chain:?}"
        );
    }
    // Set up from here before the wallet was added: fresh still.
    assert_eq!(
        decide_xmss_arrival(set_up(made), &holds(true, 0)),
        XmssArrival::Fresh
    );
    // The words were typed in elsewhere and used, or the account set up
    // there: this device's copy is not the only one.
    for (chain, used) in [
        (holds(true, 0), XmssUse::SetUpElsewhere),
        (XmssChain::Unfinished, XmssUse::SetUpElsewhere),
        (holds(true, 2), XmssUse::Signed { next_leaf: 2 }),
        (holds(false, 0), XmssUse::Rotated),
        (XmssChain::Moved, XmssUse::Moved),
    ] {
        assert_eq!(
            decide_xmss_arrival(made, &chain),
            XmssArrival::Restored(used),
            "{chain:?}"
        );
    }
}

#[test]
fn words_typed_in_are_restored_without_a_question_once_the_chain_shows_use() {
    let typed = facts(false, false, None);
    assert_eq!(
        decide_xmss_arrival(typed, &holds(true, 1)),
        XmssArrival::Restored(XmssUse::Signed { next_leaf: 1 })
    );
    assert_eq!(
        decide_xmss_arrival(typed, &holds(false, 0)),
        XmssArrival::Restored(XmssUse::Rotated)
    );
    assert_eq!(
        decide_xmss_arrival(typed, &XmssChain::Moved),
        XmssArrival::Restored(XmssUse::Moved)
    );
    // Marks do not cover a later key.
    assert_eq!(
        decide_xmss_arrival(facts(false, true, Some(200)), &holds(false, 0)),
        XmssArrival::Restored(XmssUse::Rotated)
    );
}

#[test]
fn an_account_another_device_set_up_makes_the_wallet_restored_without_a_question() {
    // Device A made the words, added its XMSS wallet fresh and set the
    // account up, which takes no signature: key 0, every leaf left. The
    // person types the words on B. A has not signed yet, so "did a copy
    // ever sign" would be answered No, and both would sign from leaf 0.
    let typed = facts(false, false, None);
    for chain in [holds(true, 0), XmssChain::Unfinished] {
        assert_eq!(
            decide_xmss_arrival(typed, &chain),
            XmssArrival::Restored(XmssUse::SetUpElsewhere),
            "{chain:?}"
        );
    }
    // Set up from B itself, before the wallet was removed and added again:
    // the person is asked, told the account is the one set up here.
    assert_eq!(
        decide_xmss_arrival(set_up(typed), &holds(true, 0)),
        XmssArrival::Ask(XmssSeen::SetUpHere)
    );
}

#[test]
fn no_sign_of_use_on_the_chain_proves_nothing_so_the_person_is_asked() {
    let typed = facts(false, false, None);
    assert_eq!(
        decide_xmss_arrival(typed, &XmssChain::Absent),
        XmssArrival::Ask(XmssSeen::NoAccount)
    );
    assert_eq!(
        decide_xmss_arrival(typed, &XmssChain::Unusable),
        XmssArrival::Ask(XmssSeen::Unusable)
    );
    // No node: asked all the same, saying the chain was not checked.
    let unread = decide_xmss_arrival(typed, &XmssChain::Unread);
    assert_eq!(unread, XmssArrival::Ask(XmssSeen::Unread));
    assert!(!unread.checked());
    // Typed-in words with marks of their own (a vault moved here with its
    // marks, or typed in again): still asked, since the words were out.
    assert_eq!(
        decide_xmss_arrival(facts(false, true, Some(5)), &XmssChain::Absent),
        XmssArrival::Ask(XmssSeen::NoAccount)
    );
}

#[test]
fn words_made_here_and_added_again_come_in_fresh_while_their_marks_cover_the_chain() {
    // Fresh copies sign below the leaves kept for recovery, and restored
    // ones only among them (rotate_tests), so a copy of these words that
    // came in restored elsewhere cannot share a leaf with this one: the
    // marks need only cover what fresh signing used.
    let again = set_up(facts(true, true, Some(5)));
    for chain in [
        XmssChain::Unread,
        XmssChain::Absent,
        holds(true, 0),
        holds(true, 5),
    ] {
        assert_eq!(
            decide_xmss_arrival(again, &chain),
            XmssArrival::Fresh,
            "{chain:?}"
        );
    }
    // More used on chain than this device signed: another copy did.
    assert_eq!(
        decide_xmss_arrival(again, &holds(true, 6)),
        XmssArrival::Restored(XmssUse::Signed { next_leaf: 6 })
    );
    // The account was not set up from here: another device has the key.
    assert_eq!(
        decide_xmss_arrival(facts(true, true, Some(5)), &holds(true, 5)),
        XmssArrival::Restored(XmssUse::SetUpElsewhere)
    );
    // Added before, its marks gone (a vault copied to a new machine without
    // them): asked.
    assert_eq!(
        decide_xmss_arrival(facts(true, true, None), &XmssChain::Absent),
        XmssArrival::Ask(XmssSeen::NoAccount)
    );
}

#[test]
fn a_read_says_what_is_at_the_address() {
    let key = [7u8; 64];
    assert_eq!(XmssChain::of(None, &key), XmssChain::Unread);
    assert_eq!(
        XmssChain::of(Some(&WalletAccount::Absent), &key),
        XmssChain::Absent
    );
    assert_eq!(
        XmssChain::of(Some(&WalletAccount::Unfinished { len: 40 }), &key),
        XmssChain::Unfinished
    );
    assert_eq!(
        XmssChain::of(Some(&WalletAccount::Unusable(VectorError::Truncated)), &key),
        XmssChain::Unusable
    );
    assert_eq!(
        XmssChain::of(Some(&WalletAccount::Moved { now: None }), &key),
        XmssChain::Moved
    );
}

#[test]
fn the_vault_and_the_marks_give_the_facts() {
    let seed = Bip39Seed::from_phrase(PHRASE, "").unwrap();
    let mut data = VaultData::default();
    let typed = data.add_seed("Typed", &seed, false).unwrap();
    let first_key = data.xmss_first_key(typed, 0).unwrap();
    let account = xmss_account(&first_key).unwrap();
    let mut marks = LeafMarks::open(MemoryStore::new());

    // Typed in: asked, whether or not the chain was read.
    assert_eq!(
        xmss_arrival(
            &data,
            &marks,
            typed,
            0,
            &first_key,
            &XmssChain::Absent,
            false
        )
        .unwrap(),
        XmssArrival::Ask(XmssSeen::NoAccount)
    );

    // Made here, never added: fresh, and the chain is not consulted.
    let mut made = VaultData::default();
    let here = made.add_seed("Made", &seed, true).unwrap();
    assert_eq!(
        xmss_arrival(
            &made,
            &marks,
            here,
            0,
            &first_key,
            &XmssChain::Unread,
            false
        )
        .unwrap(),
        XmssArrival::Fresh
    );

    // Added once and removed: the number remembers, and with no marks the
    // person is asked.
    let added = made.open_kind(here, 0, XMSS, "Made · XMSS").unwrap();
    assert_eq!(made.xmss_first_key(here, 0).unwrap(), first_key);
    made.remove_wallet(added[0]);
    assert_eq!(
        xmss_arrival(
            &made,
            &marks,
            here,
            0,
            &first_key,
            &XmssChain::Unread,
            false
        )
        .unwrap(),
        XmssArrival::Ask(XmssSeen::Unread)
    );
    // Marks of the first key, kept past the removal: fresh again, as far as
    // the chain agrees.
    marks.raise(&account, &first_key, 2).unwrap();
    let chain = |next_leaf| XmssChain::Holds {
        first: true,
        next_leaf,
    };
    assert_eq!(
        xmss_arrival(&made, &marks, here, 0, &first_key, &chain(2), true).unwrap(),
        XmssArrival::Fresh
    );
    assert_eq!(
        xmss_arrival(&made, &marks, here, 0, &first_key, &chain(3), true).unwrap(),
        XmssArrival::Restored(XmssUse::Signed { next_leaf: 3 })
    );
}

#[test]
fn the_answer_given_is_what_the_wallet_keeps() {
    let seed = Bip39Seed::from_phrase(PHRASE, "").unwrap();
    for restored in [false, true] {
        let mut data = VaultData::default();
        let typed = data.add_seed("Typed", &seed, false).unwrap();
        let added = data
            .open_kind_as(typed, 0, XMSS, "Typed · XMSS", Some(restored))
            .unwrap();
        let wallet = data.wallets.iter().find(|w| w.id == added[0]).unwrap();
        let phrase = wallet.vector_phrase().unwrap();
        assert_eq!((phrase.index, phrase.restored), (0, restored));
    }
    // With no answer the rule stands: typed-in words come in restored.
    let mut data = VaultData::default();
    let typed = data.add_seed("Typed", &seed, false).unwrap();
    let added = data.open_kind(typed, 0, XMSS, "Typed · XMSS").unwrap();
    let wallet = data.wallets.iter().find(|w| w.id == added[0]).unwrap();
    assert!(wallet.vector_phrase().unwrap().restored);
}
