//! Tests of how an account's XMSS wallet comes in: fresh, restored, or
//! asked about.

use super::arrival::{
    decide_xmss_arrival, xmss_account, xmss_arrival, XmssArrival, XmssChain, XmssFacts, XmssUse,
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
    }
}

/// Every chain a read can give, with a used first key both under and over
/// the marks `MARKS` holds.
fn chains() -> Vec<XmssChain> {
    vec![
        XmssChain::Unread,
        XmssChain::NoAccount,
        XmssChain::Holds {
            first: true,
            next_leaf: 0,
        },
        XmssChain::Holds {
            first: true,
            next_leaf: 3,
        },
        XmssChain::Holds {
            first: true,
            next_leaf: 9,
        },
        XmssChain::Holds {
            first: false,
            next_leaf: 0,
        },
        XmssChain::Holds {
            first: false,
            next_leaf: 4,
        },
        XmssChain::Moved,
    ]
}

const MARKS: [Option<u32>; 4] = [None, Some(0), Some(3), Some(5)];

/// The rule each combination follows, written out once more, apart from
/// the code that applies it.
fn expected(facts: XmssFacts, chain: &XmssChain) -> XmssArrival {
    // Words made here, added for the first time: no other copy, no read.
    if facts.made_here && !facts.opened_before {
        return XmssArrival::Fresh;
    }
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
    // Added here before from words made here, with its marks still here.
    if facts.made_here && facts.own_mark.is_some() {
        return XmssArrival::Fresh;
    }
    XmssArrival::Ask {
        checked: *chain != XmssChain::Unread,
    }
}

#[test]
fn every_combination_comes_in_as_the_rule_says() {
    let mut seen = Vec::new();
    for made_here in [false, true] {
        for opened_before in [false, true] {
            for own_mark in MARKS {
                for chain in chains() {
                    let facts = facts(made_here, opened_before, own_mark);
                    let got = decide_xmss_arrival(facts, &chain);
                    assert_eq!(got, expected(facts, &chain), "{facts:?} {chain:?}");
                    seen.push(got);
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
        XmssArrival::Ask { checked: true },
        XmssArrival::Ask { checked: false },
    ] {
        assert!(seen.contains(&answer), "{answer:?}");
    }
}

#[test]
fn words_made_here_come_in_fresh_the_first_time_whatever_the_chain_says() {
    for chain in chains() {
        assert_eq!(
            decide_xmss_arrival(facts(true, false, None), &chain),
            XmssArrival::Fresh,
            "{chain:?}"
        );
    }
}

#[test]
fn words_typed_in_are_restored_without_a_question_once_the_chain_shows_use() {
    let typed = facts(false, false, None);
    assert_eq!(
        decide_xmss_arrival(
            typed,
            &XmssChain::Holds {
                first: true,
                next_leaf: 1
            }
        ),
        XmssArrival::Restored(XmssUse::Signed { next_leaf: 1 })
    );
    assert_eq!(
        decide_xmss_arrival(
            typed,
            &XmssChain::Holds {
                first: false,
                next_leaf: 0
            }
        ),
        XmssArrival::Restored(XmssUse::Rotated)
    );
    assert_eq!(
        decide_xmss_arrival(typed, &XmssChain::Moved),
        XmssArrival::Restored(XmssUse::Moved)
    );
    // Even the device's own marks do not make a later key its own: another
    // copy may have rotated it.
    assert_eq!(
        decide_xmss_arrival(
            facts(true, true, Some(256)),
            &XmssChain::Holds {
                first: false,
                next_leaf: 0
            }
        ),
        XmssArrival::Restored(XmssUse::Rotated)
    );
}

#[test]
fn no_sign_of_use_on_the_chain_proves_nothing_so_the_person_is_asked() {
    let typed = facts(false, false, None);
    for chain in [
        XmssChain::NoAccount,
        XmssChain::Holds {
            first: true,
            next_leaf: 0,
        },
    ] {
        assert_eq!(
            decide_xmss_arrival(typed, &chain),
            XmssArrival::Ask { checked: true }
        );
    }
    // No node: asked all the same, saying the chain was not checked.
    assert_eq!(
        decide_xmss_arrival(typed, &XmssChain::Unread),
        XmssArrival::Ask { checked: false }
    );
    // Typed-in words with marks of their own (a vault moved here with its
    // marks, or typed in again): still asked, since the words were out.
    assert_eq!(
        decide_xmss_arrival(facts(false, true, Some(5)), &XmssChain::NoAccount),
        XmssArrival::Ask { checked: true }
    );
}

#[test]
fn words_made_here_and_added_again_come_in_fresh_while_their_marks_cover_the_chain() {
    let again = facts(true, true, Some(5));
    for chain in [
        XmssChain::Unread,
        XmssChain::NoAccount,
        XmssChain::Holds {
            first: true,
            next_leaf: 5,
        },
    ] {
        assert_eq!(
            decide_xmss_arrival(again, &chain),
            XmssArrival::Fresh,
            "{chain:?}"
        );
    }
    // More used on chain than this device signed: another copy did.
    assert_eq!(
        decide_xmss_arrival(
            again,
            &XmssChain::Holds {
                first: true,
                next_leaf: 6
            }
        ),
        XmssArrival::Restored(XmssUse::Signed { next_leaf: 6 })
    );
    // Added before, its marks gone (a vault copied to a new machine without
    // them): asked.
    assert_eq!(
        decide_xmss_arrival(facts(true, true, None), &XmssChain::NoAccount),
        XmssArrival::Ask { checked: true }
    );
}

#[test]
fn a_read_says_no_account_unless_one_is_there_to_use() {
    let key = [7u8; 64];
    assert_eq!(XmssChain::of(None, &key), XmssChain::Unread);
    assert_eq!(
        XmssChain::of(Some(&WalletAccount::Absent), &key),
        XmssChain::NoAccount
    );
    assert_eq!(
        XmssChain::of(Some(&WalletAccount::Unfinished { len: 40 }), &key),
        XmssChain::NoAccount
    );
    assert_eq!(
        XmssChain::of(Some(&WalletAccount::Unusable(VectorError::Truncated)), &key),
        XmssChain::NoAccount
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
        xmss_arrival(&data, &marks, typed, 0, &first_key, &XmssChain::NoAccount).unwrap(),
        XmssArrival::Ask { checked: true }
    );

    // Made here, never added: fresh, and the chain is not consulted.
    let mut made = VaultData::default();
    let here = made.add_seed("Made", &seed, true).unwrap();
    assert_eq!(
        xmss_arrival(&made, &marks, here, 0, &first_key, &XmssChain::Unread).unwrap(),
        XmssArrival::Fresh
    );

    // Added once and removed: the number remembers, and with no marks the
    // person is asked.
    let added = made.open_kind(here, 0, XMSS, "Made · XMSS").unwrap();
    assert_eq!(made.xmss_first_key(here, 0).unwrap(), first_key);
    made.remove_wallet(added[0]);
    assert_eq!(
        xmss_arrival(&made, &marks, here, 0, &first_key, &XmssChain::Unread).unwrap(),
        XmssArrival::Ask { checked: false }
    );
    // Marks of the first key, kept past the removal: fresh again, as far as
    // the chain agrees.
    marks.raise(&account, &first_key, 2).unwrap();
    let chain = |next_leaf| XmssChain::Holds {
        first: true,
        next_leaf,
    };
    assert_eq!(
        xmss_arrival(&made, &marks, here, 0, &first_key, &chain(2)).unwrap(),
        XmssArrival::Fresh
    );
    assert_eq!(
        xmss_arrival(&made, &marks, here, 0, &first_key, &chain(3)).unwrap(),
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
