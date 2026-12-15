//! Tests of moving a hash-based account to its next key.

use super::{next_key_target, RotationError};
use crate::ids::WalletId;
use crate::wallets::record::{Authority, WalletRecord};
use crate::wallets::vector::{SchemeId, PROGRAM_ID};
use wallet_vault::SecretBytes;

fn held(scheme: SchemeId) -> WalletRecord {
    WalletRecord::vector(
        "Here",
        scheme,
        PROGRAM_ID,
        vec![5; scheme.key_len()],
        Authority::Held {
            secret: SecretBytes(vec![1; 32]),
            next_leaf: 7,
        },
    )
}

fn outside(label: &str, scheme: SchemeId) -> WalletRecord {
    WalletRecord::vector(
        label,
        scheme,
        PROGRAM_ID,
        vec![6; scheme.key_len()],
        Authority::Outside,
    )
}

fn held_secret(wallet: &WalletRecord) -> (Vec<u8>, u32) {
    match wallet.kind.vector_settings().unwrap().authority {
        Authority::Held { secret, next_leaf } => (secret.0.clone(), *next_leaf),
        _ => unreachable!(),
    }
}

#[test]
fn the_next_key_is_installed_only_once_the_account_holds_it() {
    let mut wallet = held(SchemeId::Xmss);
    assert_eq!(
        wallet.install_vector_next_secret(&[0; 41], true),
        Err(RotationError::NothingPending("Here".into()))
    );
    wallet.prepare_vector_next_key(&[]).unwrap();
    let next = wallet.vector_prepared_next_key().unwrap().to_vec();
    assert_eq!(
        wallet.prepare_vector_next_key(&[]),
        Err(RotationError::AlreadyPrepared("Here".into()))
    );

    // The chain still holds the current key: the seed that controls the
    // account stays.
    let before = held_secret(&wallet);
    assert_eq!(
        wallet.install_vector_next_secret(&[5; 41], true),
        Err(RotationError::NotLanded("Here".into()))
    );
    assert_eq!(held_secret(&wallet), before);

    wallet.install_vector_next_secret(&next, true).unwrap();
    let (secret, next_leaf) = held_secret(&wallet);
    assert_ne!(secret, before.0);
    assert_eq!(next_leaf, 0);
    // XMSS keeps signing with the new key until it runs low.
    assert!(wallet.vector_next_pubkey().is_none());
}

#[test]
fn a_scanned_next_key_goes_only_to_a_wallet_whose_key_is_elsewhere() {
    let mut here = held(SchemeId::Xmss);
    here.prepare_vector_next_key(&[]).unwrap();
    let prepared = here.vector_prepared_next_key().unwrap().to_vec();
    assert_eq!(
        here.accept_vector_next_pubkey(vec![9; 41]),
        Err(RotationError::NotHeldHere("Here".into()))
    );
    // What this device made is untouched.
    assert_eq!(here.vector_prepared_next_key(), Some(prepared.as_slice()));

    let there = outside("There", SchemeId::Xmss);
    let wallets = vec![here.clone(), there.clone()];
    let byte = &SchemeId::Xmss.verifier().to_bytes();
    assert_eq!(
        next_key_target(&wallets, None, byte, &[9; 41]),
        Ok(there.id)
    );
    // Only the wallet kept here has that scheme.
    assert_eq!(
        next_key_target(&[here.clone()], Some(here.id), byte, &[9; 41]),
        Err(RotationError::NoWallet("XMSS"))
    );
}

#[test]
fn a_scanned_next_key_names_its_wallet_or_is_refused() {
    let (a, b) = (outside("A", SchemeId::Xmss), outside("B", SchemeId::Xmss));
    let wallets = vec![a.clone(), b.clone()];
    let byte = &SchemeId::Xmss.verifier().to_bytes();
    assert_eq!(
        next_key_target(&wallets, None, byte, &[9; 41]),
        Err(RotationError::Choose("XMSS"))
    );
    assert_eq!(
        next_key_target(&wallets, Some(WalletId::new()), byte, &[9; 41]),
        Err(RotationError::Choose("XMSS"))
    );
    assert_eq!(
        next_key_target(&wallets, Some(b.id), byte, &[9; 41]),
        Ok(b.id)
    );
    assert_eq!(
        next_key_target(&wallets, Some(b.id), byte, &[9; 40]),
        Err(RotationError::KeyLength {
            scheme: "XMSS",
            expected: 41,
            found: 40
        })
    );
    assert_eq!(
        next_key_target(
            &wallets,
            None,
            &SchemeId::Ed25519.verifier().to_bytes(),
            &[9; 32]
        ),
        Err(RotationError::KeepsItsKey("Ed25519"))
    );
    assert_eq!(
        next_key_target(&wallets, None, &[99; 32], &[9; 41]),
        Err(RotationError::UnknownScheme)
    );
}

#[test]
fn an_account_on_a_key_this_device_did_not_move_it_to_counts_as_restored() {
    use crate::wallets::vector::phrase_key;
    const PHRASE: &str =
        "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
    let made = || {
        WalletRecord::vector_from_phrase("Tree", SchemeId::Xmss, PROGRAM_ID, PHRASE, false).unwrap()
    };
    let key = |index| phrase_key(PHRASE, SchemeId::Xmss, index).unwrap().0;

    // The next key it made itself, once the account holds it by a move
    // this device signed: expected.
    let mut wallet = made();
    wallet.prepare_vector_next_key(&[]).unwrap();
    assert_eq!(
        wallet.adopt_vector_key_found(&[], &key(1), 3, None, true),
        Ok(Some(1))
    );
    assert_eq!(
        wallet.vector_phrase().map(|p| (p.index, p.restored)),
        Some((1, false))
    );
    // The same key, reached by a move nothing shows was this device's:
    // every copy that rotated at that nonce made the same next key.
    let mut wallet = made();
    wallet.prepare_vector_next_key(&[]).unwrap();
    assert_eq!(wallet.adopt_vector_key(&[], &key(1), 3), Ok(Some(1)));
    assert_eq!(
        wallet.vector_phrase().map(|p| (p.index, p.restored)),
        Some((1, true))
    );

    // A key further on, or one it moved past: another copy may have used
    // it, so only a move at its last leaf is signed.
    for (index, from) in [(2, 0), (0, 3)] {
        let mut wallet = made();
        for _ in 0..from {
            wallet.prepare_vector_next_key(&[]).unwrap();
            let next = wallet.vector_next_pubkey().unwrap().to_vec();
            wallet.install_vector_next_secret(&next, true).unwrap();
        }
        assert_eq!(
            wallet.adopt_vector_key(&[], &key(index), 5),
            Ok(Some(index))
        );
        assert_eq!(
            wallet.vector_phrase().map(|p| (p.index, p.restored)),
            Some((index, true)),
            "found key {index} from key {from}"
        );
    }
}

#[test]
fn a_key_that_never_moves_made_from_a_phrase_is_never_restored_and_takes_no_next_key() {
    const PHRASE: &str =
        "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
    for scheme in [SchemeId::Ed25519, SchemeId::MlDsa44, SchemeId::Falcon512] {
        // Typed in again: the same key, which signs as it did. Only a key
        // that runs out of signatures has to move first.
        let made =
            WalletRecord::vector_from_phrase("Words", scheme, PROGRAM_ID, PHRASE, false).unwrap();
        let mut again =
            WalletRecord::vector_from_phrase("Words", scheme, PROGRAM_ID, PHRASE, true).unwrap();
        assert_eq!(made.kind, again.kind, "{scheme:?}");
        assert_eq!(
            again.vector_phrase().map(|p| (p.index, p.restored)),
            Some((0, false))
        );
        assert_eq!(
            again.prepare_vector_next_key(&[]),
            Err(RotationError::KeepsItsKey(scheme.label()))
        );
    }
}

#[test]
fn a_phrase_key_installed_with_no_own_move_shown_comes_in_restored() {
    const PHRASE: &str =
        "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
    for fresh in [true, false] {
        let mut wallet =
            WalletRecord::vector_from_phrase("Tree", SchemeId::Xmss, PROGRAM_ID, PHRASE, false)
                .unwrap();
        wallet.prepare_vector_next_key(&[]).unwrap();
        let next = wallet.vector_prepared_next_key().unwrap().to_vec();
        wallet.install_vector_next_secret(&next, fresh).unwrap();
        assert_eq!(
            wallet.vector_phrase().map(|p| (p.index, p.restored)),
            Some((1, !fresh))
        );
    }
}
