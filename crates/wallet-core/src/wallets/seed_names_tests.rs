//! Tests of the names an account gives its wallets, and how they follow a
//! rename of the account or of a sub-account (D35).

use super::*;
use crate::book::address_book::Origin;
use crate::keys::derive::{derive_batch, Bip39Seed};
use crate::wallets::import::NewSigner;
use crate::wallets::record::WalletRecord;
use crate::wallets::vector::SchemeId;

const PHRASE: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon art";

fn seed() -> Bip39Seed {
    Bip39Seed::from_phrase(PHRASE, "").unwrap()
}

/// The same words under a passphrase: another account.
fn other_seed() -> Bip39Seed {
    Bip39Seed::from_phrase(PHRASE, "another").unwrap()
}

fn vector(scheme: SchemeId) -> SeedKind {
    SeedKind::Vector { scheme }
}

/// Every kind an account adds without a stateful key.
fn kinds() -> [SeedKind; 6] {
    [
        SeedKind::Key,
        SeedKind::Signer,
        vector(SchemeId::Ed25519),
        vector(SchemeId::MlDsa44),
        vector(SchemeId::Falcon512),
        vector(SchemeId::Mayo2),
    ]
}

fn record(data: &VaultData, id: WalletId) -> &WalletRecord {
    data.wallets.iter().find(|wallet| wallet.id == id).unwrap()
}

fn label(data: &VaultData, id: WalletId) -> &str {
    &record(data, id).label
}

/// Add `kind` at `sub` under its default name, and answer the wallet of
/// that kind.
fn add(data: &mut VaultData, seed: SeedId, sub: u32, kind: SeedKind) -> WalletId {
    let name = data
        .seeds
        .iter()
        .find(|record| record.id == seed)
        .unwrap()
        .default_label(sub, kind);
    named(data, seed, sub, kind, &name)
}

/// Add `kind` at `sub` named `name`, and answer the wallet of that kind.
fn named(data: &mut VaultData, seed: SeedId, sub: u32, kind: SeedKind, name: &str) -> WalletId {
    data.open_kind(seed, sub, kind, name).unwrap();
    data.seed_wallet(seed, sub, kind).unwrap()
}

#[test]
fn a_default_name_says_which_number_and_kind() {
    assert_eq!(
        default_label(" Treasury ", 0, None, SeedKind::Key),
        "Treasury · Ed25519"
    );
    // Number 0 is the account itself, whatever its sub-account says.
    assert_eq!(
        default_label("Treasury", 0, Some("Main"), SeedKind::Key),
        "Treasury · Ed25519"
    );
    assert_eq!(
        default_label("Treasury", 2, None, SeedKind::Signer),
        "Treasury 2 · Programmatic signer"
    );
    assert_eq!(
        default_label("Treasury", 2, Some(" "), SeedKind::Signer),
        "Treasury 2 · Programmatic signer"
    );
    assert_eq!(
        default_label("Treasury", 2, Some(" Payroll "), vector(SchemeId::Xmss)),
        "Payroll of Treasury · Vector · XMSS"
    );
}

#[test]
fn a_record_names_its_numbers_by_their_names() {
    let mut data = VaultData::default();
    let id = data.add_seed("Treasury", &seed(), true).unwrap();
    data.add_sub(id, 1, Some("Payroll")).unwrap();
    data.add_sub(id, 2, None).unwrap();
    let account = &data.seeds[0];
    assert_eq!(account.number_label(0), "Treasury");
    assert_eq!(account.number_label(1), "Payroll of Treasury");
    assert_eq!(account.number_label(2), "Treasury 2");
    // A number not open has no name yet.
    assert_eq!(account.number_label(5), "Treasury 5");
    assert_eq!(
        account.default_label(1, SeedKind::Key),
        default_label("Treasury", 1, Some("Payroll"), SeedKind::Key)
    );
}

#[test]
fn renaming_the_account_renames_each_kinds_default_at_each_number() {
    let mut data = VaultData::default();
    let id = data.add_seed("first seed", &seed(), true).unwrap();
    let mut added = Vec::new();
    for sub in [0, 2] {
        for kind in kinds() {
            added.push((sub, kind, add(&mut data, id, sub, kind)));
        }
    }
    let xmss = add(&mut data, id, 0, vector(SchemeId::Xmss));
    assert_eq!(label(&data, xmss), "first seed · Vector · XMSS");
    assert_eq!(
        label(&data, added[7].2),
        "first seed 2 · Programmatic signer"
    );

    let followed = data.rename_seed(id, " Treasury ");
    assert_eq!(data.seeds[0].label, "Treasury");
    // Each number's ML-DSA-44 key came with its own wallet, under its
    // default name, which follows too.
    assert_eq!(followed.len(), added.len() + 1 + 2);
    for sub in [0, 2] {
        let own = SeedKind::TypedSigner {
            scheme: SchemeId::MlDsa44,
        };
        let wallet = data.seed_wallet(id, sub, own).unwrap();
        assert_eq!(
            label(&data, wallet),
            default_label("Treasury", sub, None, own)
        );
    }
    for (sub, kind, wallet) in &added {
        assert_eq!(
            label(&data, *wallet),
            default_label("Treasury", *sub, None, *kind),
            "{kind:?} at {sub}"
        );
    }
    assert_eq!(label(&data, xmss), "Treasury · Vector · XMSS");
    let mayo = added[5].2;
    assert_eq!(label(&data, mayo), "Treasury · Vector · MAYO-2");
    let mayo_2 = added[11].2;
    assert_eq!(label(&data, mayo_2), "Treasury 2 · Vector · MAYO-2");

    // What changed is answered, for the address book.
    let signer = added[7].2;
    let said = followed.iter().find(|one| one.wallet == signer).unwrap();
    assert_eq!(said.old, "first seed 2 · Programmatic signer");
    assert_eq!(said.new, "Treasury 2 · Programmatic signer");
    assert_eq!(said.address, record(&data, signer).address());
}

#[test]
fn a_name_that_is_not_the_default_is_kept() {
    let mut data = VaultData::default();
    let id = data.add_seed("Treasury", &seed(), true).unwrap();
    let typed = named(&mut data, id, 0, SeedKind::Key, "Hot wallet");
    // The default's words, but not as the default writes them.
    let near = named(&mut data, id, 1, SeedKind::Key, "Treasury · Ed25519");
    let other_kind = named(
        &mut data,
        id,
        2,
        SeedKind::Key,
        "Treasury 2 · Vector · XMSS",
    );
    let other = data.add_seed("Treasury", &other_seed(), true).unwrap();
    let others = add(&mut data, other, 0, SeedKind::Key);

    let followed = data.rename_seed(id, "Ops");
    assert!(followed.is_empty(), "{followed:?}");
    assert_eq!(label(&data, typed), "Hot wallet");
    assert_eq!(label(&data, near), "Treasury · Ed25519");
    assert_eq!(label(&data, other_kind), "Treasury 2 · Vector · XMSS");
    // Another account's wallet of the same name is not of this one.
    assert_eq!(label(&data, others), "Treasury · Ed25519");
}

#[test]
fn a_typed_name_equal_to_the_default_follows_too() {
    let mut data = VaultData::default();
    let id = data.add_seed("Treasury", &seed(), true).unwrap();
    let wallet = named(&mut data, id, 0, SeedKind::Key, "Treasury · Ed25519");
    data.rename_seed(id, "Ops");
    assert_eq!(label(&data, wallet), "Ops · Ed25519");
}

#[test]
fn a_wallet_at_a_path_of_its_own_keeps_its_name() {
    let mut data = VaultData::default();
    let tree = seed();
    let id = data.add_seed("Treasury", &tree, true).unwrap();
    let account = derive_batch(PHRASE, "", "m/44'/501'/0'/0'/3'", 0, 1)
        .unwrap()
        .remove(0);
    let signers = NewSigner::from_seed_accounts("Deep", PHRASE, "", &[account]);
    let deep = data
        .add_phrase_wallets("Treasury", &tree, &signers)
        .unwrap()[0];
    data.wallets
        .iter_mut()
        .find(|wallet| wallet.id == deep)
        .unwrap()
        .label = "Treasury · Ed25519".into();
    assert!(record(&data, deep).source.as_ref().unwrap().path.is_some());

    assert!(data.rename_seed(id, "Ops").is_empty());
    assert_eq!(label(&data, deep), "Treasury · Ed25519");
}

#[test]
fn an_earlier_builds_ending_follows_and_is_kept() {
    let mut data = VaultData::default();
    let id = data.add_seed("Treasury", &seed(), true).unwrap();
    // As #315 named them, then #329 the signer.
    let key = named(&mut data, id, 0, SeedKind::Key, "Treasury · Key");
    let signer = named(&mut data, id, 0, SeedKind::Signer, "Treasury · Signer");
    let key_2 = named(&mut data, id, 2, SeedKind::Key, "Treasury 2 · Key");
    let signer_2 = named(&mut data, id, 2, SeedKind::Signer, "Treasury 2 · Signer");
    // An ending another kind had is not this kind's.
    let wrong = named(&mut data, id, 3, SeedKind::Key, "Treasury 3 · Signer");

    data.rename_seed(id, "Ops");
    assert_eq!(label(&data, key), "Ops · Key");
    assert_eq!(label(&data, signer), "Ops · Signer");
    assert_eq!(label(&data, key_2), "Ops 2 · Key");
    assert_eq!(label(&data, signer_2), "Ops 2 · Signer");
    assert_eq!(label(&data, wrong), "Treasury 3 · Signer");

    data.set_sub_label(id, 2, Some("Payroll"));
    assert_eq!(label(&data, key_2), "Payroll of Ops · Key");
    assert_eq!(label(&data, signer_2), "Payroll of Ops · Signer");
}

#[test]
fn an_empty_or_unchanged_name_changes_nothing() {
    let mut data = VaultData::default();
    let id = data.add_seed("Treasury", &seed(), true).unwrap();
    let key = add(&mut data, id, 1, SeedKind::Key);
    let before = data.clone();

    assert!(data.rename_seed(id, "  ").is_empty());
    assert!(data.rename_seed(id, " Treasury ").is_empty());
    assert!(data.set_sub_label(id, 1, Some(" ")).is_empty());
    assert!(data.set_sub_label(id, 1, None).is_empty());
    // A number not open has no name to set.
    assert!(data.set_sub_label(id, 4, Some("Payroll")).is_empty());
    assert!(data.rename_seed(SeedId::new(), "Ops").is_empty());
    let same = |data: &VaultData| serde_json::to_value(data).unwrap();
    assert_eq!(same(&data), same(&before));
    assert_eq!(label(&data, key), "Treasury 1 · Ed25519");
}

#[test]
fn naming_a_sub_account_renames_its_wallets_defaults_alone() {
    let mut data = VaultData::default();
    let id = data.add_seed("Treasury", &seed(), true).unwrap();
    let own = add(&mut data, id, 0, SeedKind::Key);
    let mut at_1 = Vec::new();
    for kind in kinds() {
        at_1.push((kind, add(&mut data, id, 1, kind)));
    }
    let typed = named(&mut data, id, 1, vector(SchemeId::Xmss), "Cold tree");
    let at_2 = add(&mut data, id, 2, SeedKind::Key);

    let followed = data.set_sub_label(id, 1, Some(" Payroll "));
    // Its ML-DSA-44 key's own wallet, added with the key, follows too.
    assert_eq!(followed.len(), at_1.len() + 1);
    let own_kind = SeedKind::TypedSigner {
        scheme: SchemeId::MlDsa44,
    };
    let own_wallet = data.seed_wallet(id, 1, own_kind).unwrap();
    assert_eq!(label(&data, own_wallet), "Payroll of Treasury · ML-DSA-44");
    for (kind, wallet) in &at_1 {
        assert_eq!(
            label(&data, *wallet),
            format!("Payroll of Treasury · {}", kind.label())
        );
    }
    assert_eq!(label(&data, typed), "Cold tree");
    assert_eq!(label(&data, own), "Treasury · Ed25519");
    assert_eq!(label(&data, at_2), "Treasury 2 · Ed25519");

    // Renamed, then its name cleared: back to the number.
    data.set_sub_label(id, 1, Some("Salaries"));
    assert_eq!(label(&data, at_1[0].1), "Salaries of Treasury · Ed25519");
    data.set_sub_label(id, 1, None);
    assert_eq!(label(&data, at_1[0].1), "Treasury 1 · Ed25519");
}

#[test]
fn a_wallet_added_after_a_rename_is_named_as_one_added_before() {
    let mut data = VaultData::default();
    let id = data.add_seed("Treasury", &seed(), true).unwrap();
    data.add_sub(id, 1, None).unwrap();
    let before = add(&mut data, id, 1, SeedKind::Key);
    data.rename_seed(id, "Ops");
    data.set_sub_label(id, 1, Some("Payroll"));
    let after = add(&mut data, id, 1, vector(SchemeId::Ed25519));
    assert_eq!(label(&data, before), "Payroll of Ops · Ed25519");
    assert_eq!(label(&data, after), "Payroll of Ops · Vector · Ed25519");
    // The Key a signer adds by itself is named the same way.
    let signer_key = {
        data.open_kind(id, 3, SeedKind::Signer, "Mine").unwrap();
        data.seed_wallet(id, 3, SeedKind::Key).unwrap()
    };
    assert_eq!(label(&data, signer_key), "Ops 3 · Ed25519");
}

#[test]
fn renames_of_the_account_and_a_sub_account_compose() {
    let mut data = VaultData::default();
    let id = data.add_seed("first seed", &seed(), true).unwrap();
    let own = add(&mut data, id, 0, SeedKind::Signer);
    let sub = add(&mut data, id, 1, SeedKind::Signer);
    let typed = named(&mut data, id, 2, SeedKind::Key, "Hot wallet");
    let both = |data: &VaultData| (label(data, own).to_string(), label(data, sub).to_string());

    data.rename_seed(id, "Treasury");
    assert_eq!(
        both(&data),
        (
            "Treasury · Programmatic signer".into(),
            "Treasury 1 · Programmatic signer".into()
        )
    );
    data.set_sub_label(id, 1, Some("Payroll"));
    assert_eq!(
        both(&data),
        (
            "Treasury · Programmatic signer".into(),
            "Payroll of Treasury · Programmatic signer".into()
        )
    );
    data.rename_seed(id, "Ops");
    assert_eq!(
        both(&data),
        (
            "Ops · Programmatic signer".into(),
            "Payroll of Ops · Programmatic signer".into()
        )
    );
    data.set_sub_label(id, 1, None);
    assert_eq!(label(&data, sub), "Ops 1 · Programmatic signer");
    assert_eq!(label(&data, typed), "Hot wallet");
    // Each name is still the one a wallet added now would get.
    assert_eq!(
        label(&data, sub),
        data.seeds[0].default_label(1, SeedKind::Signer)
    );
}

#[test]
fn a_summary_names_the_sub_account_as_its_default_does() {
    let mut data = VaultData::default();
    let id = data.add_seed("Treasury", &seed(), true).unwrap();
    let key = add(&mut data, id, 1, SeedKind::Key);
    assert_eq!(data.summary_of(record(&data, key)), "Treasury 1");
    data.set_sub_label(id, 1, Some("Payroll"));
    data.rename_seed(id, "Ops");
    assert_eq!(data.summary_of(record(&data, key)), "Payroll of Ops");
}

#[test]
fn the_book_follows_where_it_still_reads_the_old_name() {
    let mut data = VaultData::default();
    let id = data.add_seed("Treasury", &seed(), true).unwrap();
    let key = add(&mut data, id, 0, SeedKind::Key);
    let signer = add(&mut data, id, 0, SeedKind::Signer);
    let address = |data: &VaultData, id| record(data, id).address().unwrap();
    let mut book = AddressBook::new();
    book.insert_account(
        address(&data, key),
        "Treasury · Ed25519",
        Origin::Derived,
        Some(key),
    );
    // Renamed in the book by itself.
    book.insert_account(address(&data, signer), "Payroll bot", Origin::Derived, None);
    let contact = Pubkey::new_unique();
    book.insert_contact(contact, "Treasury · Ed25519");

    let followed = data.rename_seed(id, "Ops");
    follow_in_book(&mut book, &followed);
    assert_eq!(
        book.get(&address(&data, key)).unwrap().label,
        "Ops · Ed25519"
    );
    assert_eq!(
        book.get(&address(&data, signer)).unwrap().label,
        "Payroll bot"
    );
    assert_eq!(book.get(&contact).unwrap().label, "Treasury · Ed25519");
}

#[test]
fn a_typed_name_that_goes_on_after_the_default_is_kept() {
    let mut data = VaultData::default();
    let id = data.add_seed("Treasury", &seed(), true).unwrap();
    let wallet = named(&mut data, id, 0, SeedKind::Key, "Treasury · Ed25519 backup");
    assert!(data.rename_seed(id, "Ops").is_empty());
    assert_eq!(label(&data, wallet), "Treasury · Ed25519 backup");
}

#[test]
fn an_account_named_as_another_ones_sub_account_is_its_own() {
    let mut data = VaultData::default();
    // Sub-account 1 of "Treasury", unnamed, and an account named
    // "Treasury 1": their wallets' defaults read the same.
    let treasury = data.add_seed("Treasury", &seed(), true).unwrap();
    let sub = add(&mut data, treasury, 1, SeedKind::Key);
    let other = data.add_seed("Treasury 1", &other_seed(), true).unwrap();
    let own = add(&mut data, other, 0, SeedKind::Key);
    assert_eq!(label(&data, sub), "Treasury 1 · Ed25519");
    assert_eq!(label(&data, own), "Treasury 1 · Ed25519");
    let address = |data: &VaultData, id| record(data, id).address().unwrap();
    let mut book = AddressBook::new();
    for wallet in [sub, own] {
        book.insert_account(
            address(&data, wallet),
            "Treasury 1 · Ed25519",
            Origin::Derived,
            Some(wallet),
        );
    }
    let names = |data: &VaultData, book: &AddressBook| {
        [sub, own].map(|wallet| {
            (
                label(data, wallet).to_string(),
                book.get(&address(data, wallet)).unwrap().label.clone(),
            )
        })
    };
    let both = |sub: &str, own: &str| {
        [
            (sub.to_string(), sub.to_string()),
            (own.to_string(), own.to_string()),
        ]
    };
    let mut step = |data: &mut VaultData, change: &dyn Fn(&mut VaultData) -> Vec<Relabelled>| {
        let followed = change(data);
        follow_in_book(&mut book, &followed);
        names(data, &book)
    };

    // Naming the sub-account reaches its wallet alone, and so does clearing it.
    assert_eq!(
        step(&mut data, &|data| data.set_sub_label(
            treasury,
            1,
            Some("Payroll")
        )),
        both("Payroll of Treasury · Ed25519", "Treasury 1 · Ed25519")
    );
    assert_eq!(
        step(&mut data, &|data| data.set_sub_label(treasury, 1, None)),
        both("Treasury 1 · Ed25519", "Treasury 1 · Ed25519")
    );
    // Renaming the account named "Treasury 1", and back.
    assert_eq!(
        step(&mut data, &|data| data.rename_seed(other, "Cold")),
        both("Treasury 1 · Ed25519", "Cold · Ed25519")
    );
    assert_eq!(
        step(&mut data, &|data| data.rename_seed(other, "Treasury 1")),
        both("Treasury 1 · Ed25519", "Treasury 1 · Ed25519")
    );
    // Renaming "Treasury", and back.
    assert_eq!(
        step(&mut data, &|data| data.rename_seed(treasury, "Ops")),
        both("Ops 1 · Ed25519", "Treasury 1 · Ed25519")
    );
    assert_eq!(
        step(&mut data, &|data| data.rename_seed(treasury, "Treasury")),
        both("Treasury 1 · Ed25519", "Treasury 1 · Ed25519")
    );
}
