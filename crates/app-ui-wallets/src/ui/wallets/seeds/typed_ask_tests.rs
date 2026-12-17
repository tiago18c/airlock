use super::key_row::vector_offer;
use super::typed_ask::{typed_question, TYPED_ADD};
use super::*;

#[test]
fn the_question_says_the_format_is_a_proposal_that_may_strand_funds() {
    let said = typed_question(SchemeId::MlDsa44, "Treasury");
    assert_eq!(said.title, "Add the ML-DSA-44 wallet of Treasury?");
    // The key and its wallet are added together, and it is the key of
    // the Vector wallet too.
    assert!(
        said.lede.starts_with(
            "This adds the ML-DSA-44 key of Treasury, made from its recovery phrase, as a wallet"
        ),
        "{}",
        said.lede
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
    assert!(
        said.cost
            .contains("Its Vector wallet, which works on every network, is offered next."),
        "{}",
        said.cost
    );
    assert_eq!(TYPED_ADD, "Add wallet");
}

#[test]
fn a_keys_own_wallet_is_offered_as_its_key_and_named_by_its_scheme() {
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
    // The key and its wallet are one entry of the +, under one name.
    assert_eq!(Addable::Key(SchemeId::MlDsa44).label(), "ML-DSA-44");
    assert_eq!(Addable::Wallet(typed).label(), "ML-DSA-44");
    assert_eq!(Addable::Wallet(vector).label(), "Vector · ML-DSA-44");
    // Its chip on its row is the scheme, as the Ed25519 key's is.
    let chip = row_chip(typed, "Treasury · ML-DSA-44");
    assert_eq!(chip.word, "ML-DSA-44");
    assert!(chip
        .title
        .contains("signs for its address itself (SIMD-0759)"));
}

#[test]
fn the_offer_of_its_vector_wallet_names_the_key_by_its_address() {
    let said = vector_offer(SchemeId::MlDsa44, "Treasury");
    assert_eq!(said.title, "ML-DSA-44 wallet added");
    assert_eq!(
        said.lede,
        "The ML-DSA-44 key of Treasury is added, with its wallet at the address it signs for itself. Adding it made nothing on chain."
    );
    assert_eq!(said.named_by, "Address");
    assert!(
        said.vector.starts_with(
            "No public network takes ML-DSA-44 signatures by themselves yet (SIMD-0759), so that wallet acts only on a custom network."
        ),
        "{}",
        said.vector
    );
    assert!(
        said.vector.contains("at another address"),
        "{}",
        said.vector
    );
    // The old entry of the + is not pointed at any more.
    assert!(!said.vector.contains("own address"));

    // A key with no address is said as before.
    for scheme in [SchemeId::Falcon512, SchemeId::Xmss, SchemeId::Mayo2] {
        let label = scheme.label();
        let said = vector_offer(scheme, "Treasury");
        assert_eq!(said.title, format!("{label} key added"));
        assert_eq!(
            said.lede,
            format!("The {label} key of Treasury is added. Adding it made nothing on chain.")
        );
        assert_eq!(said.named_by, "SHA-256 of its public key");
        assert_eq!(
            said.vector,
            format!("The chain cannot check {label} signatures by itself yet. A Vector wallet is an account on chain that this key controls: it holds funds, and this key signs for it.")
        );
    }
}
