//! What the question before an account's XMSS wallet is added says.

use super::xmss_ask::{xmss_question, XMSS_NO, XMSS_YES};
use wallet_core::vector::XmssSeen;

const NAME: &str = "XMSS of Treasury";

#[test]
fn the_question_is_whether_another_copy_holds_the_wallet_not_only_whether_it_signed() {
    let asked = xmss_question(NAME, XmssSeen::NoAccount, true);
    assert_eq!(
        asked.title,
        "Does another device hold the XMSS key of XMSS of Treasury?"
    );
    // One device only, and why: what a leaf used twice costs.
    assert!(
        asked
            .lede
            .starts_with("An XMSS key must sign from one device only."),
        "{}",
        asked.lede
    );
    assert!(
        asked.lede.contains("a leaf used twice gives the key away"),
        "{}",
        asked.lede
    );
    assert!(asked.lede.contains("a backup, one lost"), "{}", asked.lede);
    // Asked of words made here too: they may have been typed in elsewhere.
    assert!(
        asked
            .lede
            .contains("made here and typed into another device"),
        "{}",
        asked.lede
    );
    // Holding now, or ever signing.
    assert!(
        asked
            .lede
            .contains("Does any other device or copy hold it now, or has one ever signed with it?"),
        "{}",
        asked.lede
    );
}

#[test]
fn the_cost_of_each_answer_is_said_and_no_binds_this_device_alone() {
    let asked = xmss_question(NAME, XmssSeen::NoAccount, true);
    assert_eq!(XMSS_YES, "Yes, or not sure");
    assert_eq!(XMSS_NO, "No, only this device");
    assert!(asked.offers_no);
    assert!(
        asked
            .cost
            .starts_with("Yes, or not sure: it comes in restored"),
        "{}",
        asked.cost
    );
    assert!(
        asked
            .cost
            .contains("one transaction its fee payer pays for"),
        "{}",
        asked.cost
    );
    assert!(
        asked
            .cost
            .contains("this device must be the only one that ever signs with this key"),
        "{}",
        asked.cost
    );
    assert!(
        asked.cost.contains(
            "A fresh XMSS wallet lives on one device only: if these words are added anywhere else later, answer Yes, or not sure there."
        ),
        "{}",
        asked.cost
    );
}

#[test]
fn what_the_chain_showed_is_said_and_said_to_prove_nothing() {
    for (seen, starts) in [
        (
            XmssSeen::NoAccount,
            "The chain shows no account of this key on this cluster.",
        ),
        (
            XmssSeen::Unusable,
            "What is at this key's address on this cluster is not an account it signs for",
        ),
        (
            XmssSeen::SetUpHere,
            "The chain shows the account this device set up, holding its first key with every leaf left",
        ),
    ] {
        let asked = xmss_question(NAME, seen, true);
        assert!(asked.chain.starts_with(starts), "{}", asked.chain);
        assert!(
            asked
                .chain
                .contains("That does not prove no other copy holds it: a copy that has not signed yet"),
            "{}",
            asked.chain
        );
        assert!(asked.offers_no);
        // A read handed to a device with no node is said as read.
        assert_eq!(xmss_question(NAME, seen, false), asked);
    }
}

#[test]
fn online_with_the_chain_unread_no_is_not_offered() {
    let online = xmss_question(NAME, XmssSeen::Unread, true);
    assert!(!online.offers_no);
    assert!(
        online
            .chain
            .starts_with("The node did not answer, so the chain could not be checked."),
        "{}",
        online.chain
    );
    assert!(!online.cost.contains(XMSS_NO), "{}", online.cost);
    // With no node at all (an airgapped device), only the person can tell.
    let airgap = xmss_question(NAME, XmssSeen::Unread, false);
    assert!(airgap.offers_no);
    assert_eq!(
        airgap.chain,
        "This device has no node, so the chain was not checked: only you can tell."
    );
    let read = xmss_question(NAME, XmssSeen::NoAccount, true);
    assert_eq!(airgap.title, read.title);
    assert_eq!(airgap.lede, read.lede);
    assert_eq!(airgap.cost, read.cost);
}

#[test]
fn an_account_set_up_here_may_be_another_device_s_wallet() {
    // Setting up takes no signature: the device that set the account up for
    // a wallet kept elsewhere holds no key, and must say so.
    let asked = xmss_question(NAME, XmssSeen::SetUpHere, true);
    assert!(
        asked.chain.contains(
            "Setting an account up takes no signature of its key: if this device set it up for a wallet kept on another device, that device holds the key, so answer Yes, or not sure."
        ),
        "{}",
        asked.chain
    );
}
