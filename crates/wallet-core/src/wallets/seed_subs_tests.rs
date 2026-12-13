//! Tests of adding a sub-account with its name and removing an empty one.

use super::*;
use crate::keys::derive::Bip39Seed;
use crate::wallets::seeds::{SeedKind, SeedSource};
use crate::wallets::shared_keys::exportable_sub;
use crate::wallets::vector::SchemeId;

const PHRASE: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon art";

fn account() -> (VaultData, SeedId) {
    let seed = Bip39Seed::from_phrase(PHRASE, "").unwrap();
    let mut data = VaultData::default();
    let id = data.add_seed("Treasury", &seed, true).unwrap();
    (data, id)
}

fn numbers(data: &VaultData, seed: SeedId) -> Vec<u32> {
    data.seeds
        .iter()
        .find(|record| record.id == seed)
        .unwrap()
        .subs
        .iter()
        .map(|open| open.index)
        .collect()
}

fn same(data: &VaultData) -> serde_json::Value {
    serde_json::to_value(data).unwrap()
}

#[test]
fn a_sub_account_is_named_as_it_is_added() {
    let (mut data, seed) = account();
    assert_eq!(data.seeds[0].next_sub(), 1);
    data.add_sub(seed, 1, Some("  Payroll ")).unwrap();
    data.add_sub(seed, 2, Some("   ")).unwrap();
    data.add_sub(seed, 3, None).unwrap();
    let record = &data.seeds[0];
    assert_eq!(record.sub(1).unwrap().label.as_deref(), Some("Payroll"));
    assert_eq!(record.sub(2).unwrap().label, None);
    assert_eq!(record.sub(3).unwrap().label, None);
    assert_eq!(record.next_sub(), 4);
    // The rule is the one naming it later applies.
    data.set_sub_label(seed, 3, Some(" Ops  "));
    assert_eq!(data.seeds[0].sub(3).unwrap().label, sub_label(Some("Ops")));
}

#[test]
fn adding_is_refused_at_0_at_a_number_open_and_without_the_seed() {
    let (mut data, seed) = account();
    data.add_sub(seed, 1, Some("Payroll")).unwrap();
    let before = same(&data);
    assert_eq!(data.add_sub(seed, 0, Some("x")), Err(RosterError::NotASub));
    assert_eq!(
        data.add_sub(seed, 1, Some("Other")),
        Err(RosterError::SubOpen(1))
    );
    assert_eq!(
        data.add_sub(SeedId([9; 16]), 1, None),
        Err(RosterError::NoSuchSeed)
    );
    data.seeds[0] = data.seeds[0].without_secret();
    let before_elsewhere = same(&data);
    assert!(matches!(
        data.add_sub(seed, 2, Some("x")),
        Err(RosterError::SeedElsewhere(_))
    ));
    assert_eq!(same(&data), before_elsewhere);
    assert_ne!(same(&data), before);
}

#[test]
fn a_number_removed_is_the_next_added_with_the_same_key() {
    let (mut data, seed) = account();
    for sub in 1..=3 {
        data.add_sub(seed, sub, None).unwrap();
    }
    let key_2 = data.seeds[0].sub(2).unwrap().ed25519;
    data.remove_sub(seed, 2).unwrap();
    assert_eq!(numbers(&data, seed), [0, 1, 3]);
    assert_eq!(data.seeds[0].next_sub(), 2);
    data.add_sub(seed, 2, Some("Again")).unwrap();
    assert_eq!(numbers(&data, seed), [0, 1, 2, 3]);
    assert_eq!(data.seeds[0].sub(2).unwrap().ed25519, key_2);
    assert_eq!(data.seeds[0].next_sub(), 4);
}

#[test]
fn number_0_is_never_removed() {
    let (mut data, seed) = account();
    let before = same(&data);
    assert_eq!(data.sub_removable(seed, 0), Err(RosterError::NotASub));
    assert_eq!(data.remove_sub(seed, 0), Err(RosterError::NotASub));
    assert_eq!(same(&data), before);
}

#[test]
fn a_sub_account_with_a_wallet_is_not_removed() {
    let (mut data, seed) = account();
    data.add_sub(seed, 1, None).unwrap();
    data.open_kind(seed, 1, SeedKind::Signer, "Signer").unwrap();
    let before = same(&data);
    // The Signer and the Key it needs.
    assert_eq!(data.remove_sub(seed, 1), Err(RosterError::SubHasWallets(2)));
    assert_eq!(same(&data), before);
    assert_eq!(
        RosterError::SubHasWallets(2).to_string(),
        "Remove its 2 wallets first: only an empty sub-account is removed."
    );
    assert_eq!(
        RosterError::SubHasWallets(1).to_string(),
        "Remove its wallet first: only an empty sub-account is removed."
    );
}

#[test]
fn a_wallet_at_a_path_of_the_number_keeps_it_and_one_of_no_number_does_not() {
    let (mut data, seed) = account();
    data.add_sub(seed, 2, None).unwrap();
    let key = data.open_kind(seed, 2, SeedKind::Key, "Key").unwrap()[0];
    // At the preset `m/44'/501'/2'`, the wallet is of number 2.
    let wallet = data.wallets.iter_mut().find(|w| w.id == key).unwrap();
    wallet.source = Some(SeedSource {
        seed,
        sub: 2,
        path: Some("m/44'/501'/2'".into()),
    });
    assert_eq!(
        data.sub_removable(seed, 2),
        Err(RosterError::SubHasWallets(1))
    );
    // At a path of the person's own, it is of no number.
    let wallet = data.wallets.iter_mut().find(|w| w.id == key).unwrap();
    wallet.source = Some(SeedSource::other_path(seed, "m/44'/501'/2'/0'/7'".into()));
    assert_eq!(data.sub_removable(seed, 2), Ok(()));
}

#[test]
fn keys_with_no_wallet_go_with_the_sub_account() {
    let (mut data, seed) = account();
    data.add_sub(seed, 1, None).unwrap();
    data.add_key(seed, 1, SchemeId::Falcon512).unwrap();
    assert!(data.seeds[0]
        .sub(1)
        .unwrap()
        .key(SchemeId::Falcon512)
        .is_some());
    data.remove_sub(seed, 1).unwrap();
    assert_eq!(numbers(&data, seed), [0]);
    // Added again, the key is not there until it is added again, and then
    // it is the same key.
    data.add_sub(seed, 1, None).unwrap();
    assert!(data.seeds[0].sub(1).unwrap().keys.is_empty());
}

#[test]
fn a_sub_account_that_notes_a_closed_wallet_is_not_removed() {
    let (mut data, seed) = account();
    data.add_sub(seed, 1, None).unwrap();
    let added = data.open_kind(seed, 1, SeedKind::Signer, "Signer").unwrap();
    data.mark_closed(added[1]);
    for id in added {
        data.remove_wallet(id);
    }
    let before = same(&data);
    assert_eq!(
        data.remove_sub(seed, 1),
        Err(RosterError::SubClosed("Programmatic signer".into()))
    );
    assert_eq!(same(&data), before);
}

#[test]
fn without_the_seed_removing_drops_only_the_record() {
    let (mut data, seed) = account();
    data.add_sub(seed, 1, None).unwrap();
    data.add_sub(seed, 2, Some("Payroll")).unwrap();
    data.seeds[0] = data.seeds[0].without_secret();
    data.remove_sub(seed, 2).unwrap();
    assert_eq!(numbers(&data, seed), [0, 1]);
    assert!(data.seeds[0].secret.is_none());
}

#[test]
fn removing_leaves_the_export_of_the_other_numbers_as_it_was() {
    let (mut data, seed) = account();
    for sub in 1..=3 {
        data.add_sub(seed, sub, None).unwrap();
    }
    data.open_kind(seed, 1, SeedKind::Key, "One").unwrap();
    data.open_kind(seed, 3, SeedKind::Signer, "Three").unwrap();
    let before: Vec<_> = [0, 1, 3]
        .iter()
        .map(|sub| exportable_sub(&data, seed, *sub))
        .collect();
    data.remove_sub(seed, 2).unwrap();
    let after: Vec<_> = [0, 1, 3]
        .iter()
        .map(|sub| exportable_sub(&data, seed, *sub))
        .collect();
    assert_eq!(before, after);
    assert!(exportable_sub(&data, seed, 2).is_err());
}
