//! What the question before an account's XMSS wallet is added says.

use super::xmss_ask::{xmss_question, XMSS_NO, XMSS_YES};

const NAME: &str = "XMSS of Treasury";

#[test]
fn the_question_names_the_wallet_and_why_it_is_asked() {
    let asked = xmss_question(NAME, true, true);
    assert_eq!(
        asked.title,
        "Has the XMSS key of XMSS of Treasury ever signed elsewhere?"
    );
    // Why: another copy, and what a leaf used twice costs.
    assert!(asked.lede.contains("another copy"), "{}", asked.lede);
    assert!(asked.lede.contains("lost"), "{}", asked.lede);
    assert!(
        asked.lede.contains("a leaf used twice gives the key away"),
        "{}",
        asked.lede
    );
}

#[test]
fn the_cost_of_each_answer_is_said_and_the_unsure_answer_is_restored() {
    let asked = xmss_question(NAME, true, true);
    // The safe answer covers the unsure, and says what it costs.
    assert_eq!(XMSS_YES, "Yes, or not sure");
    assert_eq!(XMSS_NO, "No, never");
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
            .contains("Answer No, never only if no copy of these words ever signed"),
        "{}",
        asked.cost
    );
}

#[test]
fn a_chain_with_no_use_is_said_to_prove_nothing() {
    let asked = xmss_question(NAME, true, true);
    assert!(
        asked
            .chain
            .starts_with("The chain shows no signature of it"),
        "{}",
        asked.chain
    );
    assert!(
        asked.chain.contains("does not prove no copy signed"),
        "{}",
        asked.chain
    );
    // Even on a device with no node, a read handed to it is said as read.
    assert_eq!(xmss_question(NAME, true, false).chain, asked.chain);
}

#[test]
fn a_chain_not_read_is_said_so_online_and_offline() {
    let online = xmss_question(NAME, false, true);
    assert_eq!(
        online.chain,
        "The chain could not be read just now, so nothing was checked: only you can tell."
    );
    let airgap = xmss_question(NAME, false, false);
    assert_eq!(
        airgap.chain,
        "This device has no node, so the chain was not checked: only you can tell."
    );
    // The rest is the same wherever it is asked.
    let read = xmss_question(NAME, true, true);
    for unread in [online, airgap] {
        assert_eq!(unread.title, read.title);
        assert_eq!(unread.lede, read.lede);
        assert_eq!(unread.cost, read.cost);
    }
}
