//! What `wallets/vector` writes out by hand, held to the program's client
//! crate, `vector-core` of our fork, under our program and verifier IDs.

use super::*;
use vector_core::{find_vector_pda, VectorAccount as CoreAccount};

#[test]
fn the_program_and_verifiers_are_our_deployment() {
    assert_eq!(
        PROGRAM_ID.to_string(),
        "DbtwJUKgyCDmYds6k1137Pq28hX9g12LtfCWLkDHAzib"
    );
    let deployed = [
        (
            SchemeId::Ed25519,
            "HDNyTFV8Z7UKeyDiYbPGtcZu6GcpnXyhVvgDJ3tdvnEM",
        ),
        (
            SchemeId::Falcon512,
            "BaBGKiGZxNxfSfeRTFHyYWh15m11bqEj4Dj6eRhhFqfU",
        ),
        (
            SchemeId::MlDsa44,
            "6LoEpAAt7gL7o3QznFTBeCSAhMLWWhUShPsfvy1QjhFh",
        ),
        (
            SchemeId::Winternitz,
            "4eXpvxRmPvGYrnMaLTvtr5jX4YNNTeqgMGqjwtBqwZvc",
        ),
        (
            SchemeId::Xmss,
            "8g1iFffdk1rijdWT6dCTbnAdzB3FSc3bzeLAiUKcTrEp",
        ),
    ];
    assert_eq!(deployed.len(), SchemeId::ALL.len());
    for (scheme, verifier) in deployed {
        assert_eq!(scheme.verifier().to_string(), verifier, "{scheme:?}");
        assert_eq!(SchemeId::from_verifier(&scheme.verifier()), Some(scheme));
    }
    // The verifiers of the schemes the app dropped are none of its schemes.
    for dropped in [vector_core::SECP256K1, vector_core::EIP191, PROGRAM_ID] {
        assert_eq!(SchemeId::from_verifier(&dropped), None);
    }
}

#[test]
fn the_layout_is_the_crates() {
    assert_eq!(HEADER_LEN, CoreAccount::HEADER_LEN);
    assert_eq!(HEADER_LEN, vector_verifier::IDENTITY);
    assert_eq!(
        PASSTHROUGH_DISCRIMINATOR,
        vector_core::PASSTHROUGH_DISCRIMINATOR
    );
    assert_eq!(ADVANCE_DISCRIMINATOR, vector_core::ADVANCE_DISCRIMINATOR);
    assert_eq!(
        MAX_PASSTHROUGH_SIGNERS,
        vector_core::MAX_PASSTHROUGH_SIGNERS
    );
    assert_eq!(MLDSA44_SCRATCH_LEN, vector_core::MLDSA44_IDENTITY_LEN);
    assert_eq!(signed_message(&[3; 32]), vector_core::signed(&[3; 32]));
    // An advance that never expires carries the slot the program reads as
    // none: the crate writes it for `None`.
    let built = advance(
        &PENDING_MESSAGE,
        NEVER_EXPIRES,
        &[AdvanceEntry {
            scheme: SchemeId::Ed25519,
            key: &[7; 32],
            next_key: &[],
            signature: &[0; 64],
        }],
    )
    .unwrap();
    assert_eq!(advance_valid_until(&built[1].data), Some(NEVER_EXPIRES));
}

#[test]
fn the_system_pda_is_the_one_the_crate_derives() {
    let account = address(&PROGRAM_ID, SchemeId::Ed25519, &[7; 32]).unwrap();
    assert_eq!(
        system_pda(&account),
        vector_core::find_system_pda(&account).0
    );
}

#[test]
fn every_address_is_the_one_the_crate_derives_from_the_identity() {
    let (falcon, _) = new_falcon512_authority();
    for scheme in SchemeId::ALL {
        let key = match scheme {
            SchemeId::Falcon512 => falcon.clone(),
            _ => vec![7; scheme.key_len()],
        };
        let identity = identity(scheme, &key).unwrap();
        assert_eq!(identity.len(), scheme.identity_len(), "{scheme:?}");
        let (expected, _) = find_vector_pda(&scheme.verifier(), &identity);
        assert_eq!(
            address(&PROGRAM_ID, scheme, &key).unwrap(),
            expected,
            "{scheme:?}"
        );
        assert_eq!(
            seed(scheme, &identity),
            vector_core::vector_seed(&scheme.verifier(), &identity)
        );
    }
}
