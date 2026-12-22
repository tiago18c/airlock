//! Moving a Vector wallet's account to another key: the keys offered, and
//! the record once the chain shows the move.

use super::*;
use crate::chain::RawAccount;
use crate::ids::WalletId;
use crate::keys::derive::Bip39Seed;
use crate::wallets::record::{Authority, WalletRecord};
use crate::wallets::roster::RosterError;
use crate::wallets::seeds::SeedKind;
use crate::wallets::vault::VaultData;
use crate::wallets::vector::*;

const PHRASE: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon art";

fn record(data: &VaultData, id: WalletId) -> &WalletRecord {
    data.wallets.iter().find(|wallet| wallet.id == id).unwrap()
}

/// A vault with an account whose number 0 has a Vector · Falcon-512
/// wallet, whose number 1 has an ML-DSA-44 key and no wallet of it, and a
/// hot wallet. Gives the vault, the Falcon wallet and the hot wallet.
fn vault() -> (VaultData, crate::ids::SeedId, WalletId, WalletId) {
    let mut data = VaultData::default();
    let seed = Bip39Seed::from_phrase(PHRASE, "").unwrap();
    let id = data.add_seed("Treasury", &seed, true).unwrap();
    data.add_key(id, 0, SchemeId::Falcon512).unwrap();
    let falcon = *data
        .open_kind(
            id,
            0,
            SeedKind::Vector {
                scheme: SchemeId::Falcon512,
            },
            "Falcon",
        )
        .unwrap()
        .last()
        .unwrap();
    data.add_key(id, 1, SchemeId::MlDsa44).unwrap();
    let hot = WalletRecord::from_keypair_seed("Hot", [7; 32]);
    let hot_id = hot.id;
    data.wallets.push(hot);
    (data, id, falcon, hot_id)
}

fn targets(data: &VaultData, wallet: WalletId) -> Vec<MigrationTarget> {
    data.migration_targets(wallet)
        .into_iter()
        .map(|candidate| candidate.target)
        .collect()
}

#[test]
fn the_keys_offered_are_those_no_vector_wallet_signs_with() {
    let (data, seed, falcon, hot) = vault();
    let offered = targets(&data, falcon);
    assert!(
        offered.contains(&MigrationTarget::Wallet(hot)),
        "{offered:?}"
    );
    assert!(offered.contains(&MigrationTarget::SeedKey {
        seed,
        sub: 1,
        scheme: SchemeId::MlDsa44
    }));
    // Its own key signs for it already.
    assert!(!offered.contains(&MigrationTarget::SeedKey {
        seed,
        sub: 0,
        scheme: SchemeId::Falcon512
    }));
    // A wallet that is no Vector wallet moves nothing.
    assert!(data.migration_targets(hot).is_empty());
    assert_eq!(
        data.migration_key(falcon, MigrationTarget::Wallet(falcon)),
        Err(RosterError::NotMigrationTarget)
    );
}

#[test]
fn an_xmss_key_is_not_offered_but_an_account_moved_to_one_takes_it_restored() {
    let (mut data, seed, falcon, _) = vault();
    data.add_key(seed, 1, SchemeId::Xmss).unwrap();
    let target = MigrationTarget::SeedKey {
        seed,
        sub: 1,
        scheme: SchemeId::Xmss,
    };
    assert!(!targets(&data, falcon).contains(&target));
    assert_eq!(
        data.migration_key(falcon, target),
        Err(RosterError::NotMigrationTarget)
    );
    // An earlier version could send the move, and it may still land.
    let landing = data
        .migration_landings(falcon)
        .into_iter()
        .find(|candidate| candidate.target == target)
        .unwrap();
    let address = record(&data, falcon).address();
    data.install_migration(falcon, target).unwrap();
    let moved = record(&data, falcon);
    assert_eq!(moved.address(), address);
    assert_eq!(moved.kind.vector_settings().unwrap().key, landing.key);
    assert!(moved.vector_phrase().unwrap().restored);
}

#[test]
fn a_wallet_moved_to_a_key_of_another_number_keeps_its_address_and_goes_there() {
    let (mut data, seed, falcon, _) = vault();
    let before = record(&data, falcon).clone();
    let falcon_key = before.kind.vector_settings().unwrap().key.to_vec();
    let target = MigrationTarget::SeedKey {
        seed,
        sub: 1,
        scheme: SchemeId::MlDsa44,
    };
    let (_, mldsa_key) = data.migration_key(falcon, target).unwrap();
    data.install_migration(falcon, target).unwrap();

    let moved = record(&data, falcon);
    assert_eq!(moved.label, before.label);
    assert_eq!(moved.address(), before.address());
    assert_eq!(moved.vector_account(), before.vector_account());
    let settings = moved.kind.vector_settings().unwrap();
    assert_eq!(settings.scheme, SchemeId::MlDsa44);
    assert_eq!(settings.key, mldsa_key.as_slice());
    assert_eq!(
        settings.named_by(),
        (SchemeId::Falcon512, falcon_key.as_slice())
    );
    // It is listed under number 1 now, as its ML-DSA-44 wallet, and signs
    // with that key.
    assert_eq!(moved.source.as_ref().map(|source| source.sub), Some(1));
    let mldsa = SeedKind::Vector {
        scheme: SchemeId::MlDsa44,
    };
    let falcon_kind = SeedKind::Vector {
        scheme: SchemeId::Falcon512,
    };
    assert_eq!(data.seed_wallet(seed, 1, mldsa), Some(falcon));
    assert_eq!(data.seed_wallet(seed, 0, falcon_kind), None);
    let signer = VectorSigner::from_record(&data.wallets, falcon).unwrap();
    assert_eq!(signer.key(), mldsa_key);
    let keys = record(&data, falcon).kind.vector_keys().unwrap();
    assert_eq!(Some(keys.account), before.vector_account());
    assert_eq!(
        keys.origin(),
        Some((SchemeId::Falcon512, falcon_key.as_slice()))
    );
    // A moved wallet's account cannot be told from its key elsewhere.
    assert!(!data
        .migration_targets(falcon)
        .iter()
        .any(|candidate| { candidate.target == target }));

    // Moved back to the key it was made with, it has no origin again.
    let back = MigrationTarget::SeedKey {
        seed,
        sub: 0,
        scheme: SchemeId::Falcon512,
    };
    data.install_migration(falcon, back).unwrap();
    let settings = record(&data, falcon).kind.vector_settings().unwrap();
    assert_eq!(settings.origin, None);
    assert_eq!(settings.key, falcon_key.as_slice());
    assert_eq!(
        record(&data, falcon).vector_account(),
        before.vector_account()
    );
}

#[test]
fn a_wallet_moved_to_a_hot_wallets_key_is_signed_for_by_that_wallet() {
    let (mut data, _, falcon, hot) = vault();
    let address = record(&data, falcon).address();
    let hot_key = record(&data, hot).address().unwrap();
    data.install_migration(falcon, MigrationTarget::Wallet(hot))
        .unwrap();
    let moved = record(&data, falcon);
    assert_eq!(moved.address(), address);
    let settings = moved.kind.vector_settings().unwrap();
    assert_eq!(settings.scheme, SchemeId::Ed25519);
    assert_eq!(settings.key, hot_key.to_bytes().as_slice());
    assert!(matches!(
        moved.kind,
        crate::wallets::record::WalletKind::Programmatic {
            authority: Authority::Wallet { wallet },
            ..
        } if wallet == hot
    ));
    // Its key is that wallet's.
    assert_eq!(
        VectorSigner::from_record(&data.wallets, falcon)
            .unwrap()
            .key(),
        hot_key.to_bytes().to_vec()
    );
    // The Falcon-512 key is free again, and the hot wallet's is taken.
    let offered = targets(&data, falcon);
    assert!(!offered.contains(&MigrationTarget::Wallet(hot)));
}

#[test]
fn a_move_refused_changes_nothing() {
    let (mut data, seed, falcon, hot) = vault();
    let before = serde_json::to_value(&data).unwrap();
    let not_kept = MigrationTarget::SeedKey {
        seed,
        sub: 2,
        scheme: SchemeId::MlDsa44,
    };
    assert_eq!(
        data.install_migration(falcon, not_kept),
        Err(RosterError::NotMigrationTarget)
    );
    assert_eq!(
        data.install_migration(hot, MigrationTarget::Wallet(hot)),
        Err(RosterError::NotMigrationTarget)
    );
    assert_eq!(serde_json::to_value(&data).unwrap(), before);
}

/// A complete account of `key` under `scheme`, as far as its head says.
fn account_of(scheme: SchemeId, key: &[u8]) -> RawAccount {
    let identity = stored_identity(scheme, key).unwrap();
    let mut data = vec![0u8; HEADER_LEN];
    data[64..96].copy_from_slice(scheme.verifier().as_ref());
    data.extend_from_slice(&identity);
    RawAccount {
        lamports: 1,
        data,
        owner: PROGRAM_ID,
        executable: false,
        rent_epoch: 0,
    }
}

#[test]
fn the_key_an_account_was_moved_to_is_found_among_the_candidates() {
    let (data, seed, falcon, _) = vault();
    let candidates = data.migration_targets(falcon);
    let keys: Vec<(SchemeId, &[u8])> = candidates
        .iter()
        .map(|candidate| (candidate.scheme, candidate.key.as_slice()))
        .collect();
    let at = candidates
        .iter()
        .position(|candidate| {
            candidate.target
                == MigrationTarget::SeedKey {
                    seed,
                    sub: 1,
                    scheme: SchemeId::MlDsa44,
                }
        })
        .unwrap();
    let mldsa = account_of(SchemeId::MlDsa44, &candidates[at].key);
    assert_eq!(moved_to(&PROGRAM_ID, &mldsa, &keys), Some(at));
    // Part way: the first `Initialize`'s worth, as `Migrate` leaves it.
    let mut partway = mldsa.clone();
    partway
        .data
        .truncate(HEADER_LEN + SchemeId::MlDsa44.initial_key_len());
    assert_eq!(moved_to(&PROGRAM_ID, &partway, &keys), Some(at));
    // A key none of them is.
    let other = account_of(SchemeId::Ed25519, &[3; 32]);
    assert_eq!(moved_to(&PROGRAM_ID, &other, &keys), None);
    // Another program's account.
    let mut foreign = mldsa;
    foreign.owner = solana_pubkey::Pubkey::new_unique();
    assert_eq!(moved_to(&PROGRAM_ID, &foreign, &keys), None);
}
