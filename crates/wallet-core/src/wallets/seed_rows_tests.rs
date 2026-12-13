//! Tests of which wallet stands for a key, and for a number.

use super::*;
use crate::keys::derive::Bip39Seed;
use solana_pubkey::Pubkey;

const KEY: SeedKind = SeedKind::Key;
const EPS: SeedKind = SeedKind::Signer;
const VECTOR_ED: SeedKind = SeedKind::Vector {
    scheme: SchemeId::Ed25519,
};
const FALCON: SeedKind = SeedKind::Vector {
    scheme: SchemeId::Falcon512,
};
const MLDSA: SeedKind = SeedKind::Vector {
    scheme: SchemeId::MlDsa44,
};

fn sub() -> SubAccount {
    SubAccount::from_key(0, Pubkey::new_from_array([3; 32]))
}

#[test]
fn a_key_is_stood_for_by_its_own_wallet_until_another_is_chosen() {
    let mut open = sub();
    let here = [KEY, EPS, VECTOR_ED, FALCON];
    assert_eq!(open.key_default(SchemeId::Ed25519, &here), Some(KEY));
    assert_eq!(open.key_default(SchemeId::Falcon512, &here), Some(FALCON));
    assert_eq!(open.key_default(SchemeId::MlDsa44, &here), None);

    open.choose_key_default(EPS, &here);
    assert_eq!(open.key_default(SchemeId::Ed25519, &here), Some(EPS));
    // One choice per key: choosing again replaces it.
    open.choose_key_default(VECTOR_ED, &here);
    assert_eq!(open.key_defaults, vec![VECTOR_ED]);
}

#[test]
fn a_choice_whose_wallet_is_gone_falls_back_to_the_key_then_the_first() {
    let mut open = sub();
    open.choose_key_default(EPS, &[KEY, EPS]);
    // The signer removed: the key's own wallet.
    assert_eq!(
        open.key_default(SchemeId::Ed25519, &[KEY, VECTOR_ED]),
        Some(KEY)
    );
    // Its own wallet not here either: the first of the row.
    assert_eq!(
        open.key_default(SchemeId::Ed25519, &[VECTOR_ED]),
        Some(VECTOR_ED)
    );
    // The Ed25519 row with no own wallet, only its signer.
    assert_eq!(sub().key_default(SchemeId::Ed25519, &[EPS]), Some(EPS));
}

#[test]
fn the_number_follows_its_ed25519_key_until_one_is_chosen() {
    let mut open = sub();
    let here = [KEY, EPS, FALCON];
    assert_eq!(open.number_default(&here), Some(KEY));
    open.choose_key_default(EPS, &here);
    assert_eq!(open.number_default(&here), Some(EPS));
    // No Ed25519 wallet here: the first post-quantum key's.
    assert_eq!(sub().number_default(&[FALCON, MLDSA]), Some(MLDSA));
    assert_eq!(sub().number_default(&[]), None);
}

#[test]
fn choosing_the_numbers_default_makes_it_its_keys_default() {
    let mut open = sub();
    let here = [KEY, EPS, VECTOR_ED, FALCON];
    open.choose_default(Some(VECTOR_ED));
    assert_eq!(open.number_default(&here), Some(VECTOR_ED));
    assert_eq!(open.key_default(SchemeId::Ed25519, &here), Some(VECTOR_ED));

    // Another key's wallet: the Ed25519 key keeps its own default.
    open.choose_default(Some(FALCON));
    assert_eq!(open.number_default(&here), Some(FALCON));
    assert_eq!(open.key_default(SchemeId::Ed25519, &here), Some(VECTOR_ED));
}

#[test]
fn the_numbers_default_moves_with_its_keys_default() {
    let mut open = sub();
    let here = [KEY, EPS, VECTOR_ED, FALCON];
    open.choose_default(Some(KEY));
    open.choose_key_default(EPS, &here);
    assert_eq!(open.default, Some(EPS));
    assert_eq!(open.number_default(&here), Some(EPS));

    // The number stood for by another key: it stays.
    open.choose_default(Some(FALCON));
    open.choose_key_default(VECTOR_ED, &here);
    assert_eq!(open.number_default(&here), Some(FALCON));
    assert_eq!(open.key_default(SchemeId::Ed25519, &here), Some(VECTOR_ED));

    // That key's wallet gone: the number falls back to the Ed25519 key's
    // default, and changing it moves the number again.
    let here = [KEY, EPS, VECTOR_ED];
    assert_eq!(open.number_default(&here), Some(VECTOR_ED));
    open.choose_key_default(KEY, &here);
    assert_eq!(open.number_default(&here), Some(KEY));
    assert_eq!(open.default, Some(KEY));
}

#[test]
fn a_number_chosen_before_keys_had_defaults_stands_for_its_key() {
    // A vault of this stack written before D27: only `default`.
    let mut open = sub();
    open.default = Some(EPS);
    let here = [KEY, EPS];
    assert_eq!(open.key_default(SchemeId::Ed25519, &here), Some(EPS));
    assert_eq!(open.number_default(&here), Some(EPS));
}

#[test]
fn the_vault_sets_a_keys_default_only_for_a_wallet_here() {
    let seed =
        Bip39Seed::from_phrase("abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about", "")
            .unwrap();
    let mut data = VaultData::default();
    let id = data.add_seed("Treasury", &seed, true).unwrap();
    let added = data
        .open_kind(id, 0, SeedKind::Signer, "Treasury · Programmatic signer")
        .unwrap();
    let (key, eps) = (added[0], added[1]);
    assert_eq!(data.kinds_here(id, 0), vec![KEY, EPS]);
    assert_eq!(data.default_wallet(id, 0), Some(key));

    // Not here: nothing changes.
    data.set_key_default(id, 0, VECTOR_ED);
    assert!(data.seeds[0].subs[0].key_defaults.is_empty());

    data.set_key_default(id, 0, EPS);
    assert_eq!(data.key_default_wallet(id, 0, SchemeId::Ed25519), Some(eps));
    assert_eq!(data.default_wallet(id, 0), Some(eps));

    // The number's default chosen as the key's own wallet makes it the
    // key's default again.
    data.set_default(id, 0, Some(KEY));
    assert_eq!(data.key_default_wallet(id, 0, SchemeId::Ed25519), Some(key));
    assert_eq!(data.default_wallet(id, 0), Some(key));

    // The signer removed: the key's own wallet stands for both.
    data.set_key_default(id, 0, EPS);
    data.wallets.retain(|wallet| wallet.id != eps);
    assert_eq!(data.default_wallet(id, 0), Some(key));
}
