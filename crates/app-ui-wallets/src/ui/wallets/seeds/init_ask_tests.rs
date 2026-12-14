//! When adding an account's signer or Vector wallet asks to set it up (D30).

use super::init_ask::{init_answer, InitAnswer, InitFacts};
use super::*;
use solana_pubkey::Pubkey;
use wallet_core::vector::VectorError;

const FALCON: SeedKind = SeedKind::Vector {
    scheme: SchemeId::Falcon512,
};
const XMSS: SeedKind = SeedKind::Vector {
    scheme: SchemeId::Xmss,
};

fn status(kind: SeedKind, vector: Option<VectorState>) -> KindStatus {
    KindStatus {
        kind,
        address: Pubkey::new_from_array([7; 32]),
        lamports: 0,
        vector,
    }
}

/// A read of a number with its Key, its Signer and `kind` as `state`.
fn read(kind: SeedKind, state: VectorState) -> StatusRead {
    StatusRead::Read(vec![
        status(SeedKind::Key, None),
        status(SeedKind::Signer, None),
        status(kind, Some(state)),
    ])
}

/// Online, unlocked, held, no nonce: everything that lets it ask.
fn facts(kind: SeedKind, read: Option<&StatusRead>) -> InitFacts<'_> {
    InitFacts {
        kind,
        read,
        online: true,
        unlocked: true,
        held: true,
        has_nonce: false,
    }
}

#[test]
fn a_vector_wallet_the_chain_does_not_have_is_asked_about() {
    for kind in [FALCON, XMSS] {
        let found = read(kind, VectorState::Absent);
        assert_eq!(init_answer(facts(kind, Some(&found))), InitAnswer::Ask);
    }
}

#[test]
fn a_vector_wallet_already_on_chain_is_not() {
    let found = read(
        XMSS,
        VectorState::Ready {
            nonce: [1; 32],
            leaves_left: Some(100),
        },
    );
    assert_eq!(init_answer(facts(XMSS, Some(&found))), InitAnswer::Leave);
}

/// Another device began creating the MAYO-2 account of a key this one
/// adds: it is asked about, to go on with it.
#[test]
fn a_vector_wallet_part_way_through_its_creation_is_asked_about() {
    let mayo = SeedKind::Vector {
        scheme: SchemeId::Mayo2,
    };
    let found = read(
        mayo,
        VectorState::PartWay {
            left: 4,
            of: 6,
            holds: 40_000_000,
        },
    );
    assert_eq!(init_answer(facts(mayo, Some(&found))), InitAnswer::Ask);
}

/// An account `Migrate` is moving to another key is not finished either,
/// and is still left to its row, as before part way was told apart.
#[test]
fn an_account_the_app_cannot_use_is_left_to_its_row() {
    let found = read(FALCON, VectorState::Unusable(VectorError::Unfinished));
    assert_eq!(init_answer(facts(FALCON, Some(&found))), InitAnswer::Leave);
}

#[test]
fn a_read_that_says_nothing_of_it_does_not_ask() {
    let found = StatusRead::Read(vec![status(SeedKind::Key, None)]);
    assert_eq!(init_answer(facts(FALCON, Some(&found))), InitAnswer::Leave);
}

#[test]
fn it_waits_for_the_read_after_the_add() {
    for kind in [SeedKind::Signer, FALCON] {
        assert_eq!(init_answer(facts(kind, None)), InitAnswer::Wait);
    }
}

#[test]
fn a_read_that_failed_cannot_tell_so_nothing_is_asked() {
    let failed = StatusRead::Failed("The node did not answer.".into());
    for kind in [SeedKind::Signer, FALCON] {
        assert_eq!(init_answer(facts(kind, Some(&failed))), InitAnswer::Leave);
    }
}

#[test]
fn offline_locked_or_not_held_nothing_is_asked() {
    let found = read(FALCON, VectorState::Absent);
    for kind in [SeedKind::Signer, FALCON] {
        let base = facts(kind, Some(&found));
        for changed in [
            InitFacts {
                online: false,
                ..base
            },
            InitFacts {
                unlocked: false,
                ..base
            },
            InitFacts {
                held: false,
                ..base
            },
        ] {
            assert_eq!(init_answer(changed), InitAnswer::Leave);
        }
        // Offline, it does not even wait.
        let offline = InitFacts {
            online: false,
            read: None,
            ..base
        };
        assert_eq!(init_answer(offline), InitAnswer::Leave);
    }
}

#[test]
fn a_signer_with_no_nonce_account_is_asked_about_once_read() {
    let found = read(FALCON, VectorState::Absent);
    assert_eq!(
        init_answer(facts(SeedKind::Signer, Some(&found))),
        InitAnswer::Ask
    );
}

#[test]
fn a_signer_whose_record_names_its_nonce_is_not() {
    let found = read(FALCON, VectorState::Absent);
    let with_nonce = InitFacts {
        has_nonce: true,
        ..facts(SeedKind::Signer, Some(&found))
    };
    assert_eq!(init_answer(with_nonce), InitAnswer::Leave);
}

#[test]
fn the_key_is_never_asked_about() {
    let found = read(FALCON, VectorState::Absent);
    assert_eq!(
        init_answer(facts(SeedKind::Key, Some(&found))),
        InitAnswer::Leave
    );
    assert_eq!(init_answer(facts(SeedKind::Key, None)), InitAnswer::Leave);
}

/// The + menu's chip and the key dialog say how far an account part way
/// through its creation is, not that it cannot be used.
#[test]
fn an_account_part_way_reads_as_part_way_on_the_chip_and_in_the_key_dialog() {
    let mayo = SeedKind::Vector {
        scheme: SchemeId::Mayo2,
    };
    let StatusRead::Read(found) = read(
        mayo,
        VectorState::PartWay {
            left: 4,
            of: 6,
            holds: 40_000_000,
        },
    ) else {
        unreachable!()
    };
    let (chip, care, why) = status_words(&found, mayo).unwrap();
    assert_eq!(chip, "part way · 4 of 6 left");
    assert!(care);
    assert_eq!(
        why.as_deref(),
        Some("Its account was begun, here or on another device, and 4 of the 6 transactions that create it are still to come. Initialize goes on with it.")
    );
    assert_eq!(
        super::key_row::chain_sentence(&found, mayo).as_deref(),
        Some("That Vector wallet's account was begun, here or on another device, and 4 of the 6 transactions that create it are still to come. Once it is added, Initialize goes on with it.")
    );
}
