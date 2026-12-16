use super::typed_ask::{typed_question, TYPED_ADD};
use super::*;

#[test]
fn the_question_says_the_format_is_a_proposal_that_may_strand_funds() {
    let said = typed_question(SchemeId::MlDsa44, "Treasury");
    assert_eq!(
        said.title,
        "Add the ML-DSA-44 key of Treasury as a wallet of its own?"
    );
    assert!(said.lede.contains("Vector · ML-DSA-44"), "{}", said.lede);
    for needed in [
        "SIMD-0759",
        "still a proposal",
        "Mainnet, devnet and testnet do not take it yet",
        "the way this address is made from the key included",
        "stay there for good",
    ] {
        assert!(
            said.proposal.contains(needed),
            "{needed}: {}",
            said.proposal
        );
    }
    assert!(said.cost.contains("custom network"), "{}", said.cost);
    assert_eq!(TYPED_ADD, "Add wallet");
}

#[test]
fn a_keys_own_wallet_is_offered_once_its_key_is_added_and_named_apart_from_the_key() {
    let typed = SeedKind::TypedSigner {
        scheme: SchemeId::MlDsa44,
    };
    let vector = SeedKind::Vector {
        scheme: SchemeId::MlDsa44,
    };
    let offered = kinds_offered();
    let at = |kind| offered.iter().position(|offered| *offered == kind);
    // Before the key's Vector wallet, as in its row.
    assert!(at(typed).is_some());
    assert!(at(typed) < at(vector));
    // No other scheme signs a transaction itself.
    assert_eq!(
        offered
            .iter()
            .filter(|kind| matches!(kind, SeedKind::TypedSigner { .. }))
            .count(),
        1
    );
    assert_eq!(Addable::Key(SchemeId::MlDsa44).label(), "ML-DSA-44");
    assert_eq!(Addable::Wallet(typed).label(), "ML-DSA-44 · own address");
    assert_eq!(Addable::Wallet(vector).label(), "Vector · ML-DSA-44");
    // Its chip on its row is the scheme, as the Ed25519 key's is.
    let chip = row_chip(typed, "Treasury · ML-DSA-44 key");
    assert_eq!(chip.word, "ML-DSA-44");
    assert!(chip
        .title
        .contains("signs for its address itself (SIMD-0759)"));
}
