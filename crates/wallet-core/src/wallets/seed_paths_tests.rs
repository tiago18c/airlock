//! Tests of a wallet of an account at a path of the person's own (D23): what
//! Add wallet makes of it, and what each reader of a wallet's `source` does
//! with a wallet of no number.

use super::*;
use crate::ids::SeedId;
use crate::keys::derive::{derive_batch, SOLANA_PATH_TEMPLATE};
use crate::keys::signer::WalletSigner;
use crate::wallets::record::WalletRecord;
use crate::wallets::seed_ops::SeedWallets;
use crate::wallets::seeds::SeedKind;
use crate::wallets::shared_keys::{exportable_sub, ShareError};
use solana_pubkey::Pubkey;

const ABANDON: &str =
    "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
const ZOO: &str = "zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo wrong";
const DEEP: &str = "m/44'/501'/0'/0'/3'";
const BARE: &str = "m/0'/7'";

fn seed_of(phrase: &str) -> Bip39Seed {
    Bip39Seed::from_phrase(phrase, "").unwrap()
}

fn empty() -> VaultData {
    VaultData {
        wallets: Vec::new(),
        selected: None,
        seeds: Vec::new(),
    }
}

/// What Add wallet hands over for `phrase` at the concrete `paths`, with the
/// words kept with each wallet.
fn typed(label: &str, phrase: &str, paths: &[&str]) -> Vec<NewSigner> {
    let accounts: Vec<_> = paths
        .iter()
        .map(|path| derive_batch(phrase, "", path, 0, 1).unwrap().remove(0))
        .collect();
    NewSigner::from_seed_accounts(label, phrase, "", &accounts)
}

fn record(data: &VaultData, id: WalletId) -> &WalletRecord {
    data.wallets.iter().find(|wallet| wallet.id == id).unwrap()
}

fn key_at(phrase: &str, path: &str) -> Pubkey {
    seed_of(phrase).ed25519_at(path).unwrap().1
}

/// A vault with the account of ABANDON, its Key at number 0, and a wallet
/// at DEEP, of no number. Answers the account, the Key and that wallet.
fn with_other_path() -> (VaultData, SeedId, WalletId, WalletId) {
    let mut data = empty();
    let seed = seed_of(ABANDON);
    let id = data.add_seed("Treasury", &seed, false).unwrap();
    let key = data
        .open_kind(id, 0, SeedKind::Key, "Treasury · Key")
        .unwrap()[0];
    let taken = data
        .add_phrase_wallets("Ignored", &seed, &typed("Deep", ABANDON, &[DEEP]))
        .unwrap();
    (data, id, key, taken[0])
}

#[test]
fn a_source_names_its_number_unless_its_path_is_of_none() {
    let seed = SeedId([1; 16]);
    let at = |sub, path: Option<&str>| SeedSource {
        seed,
        sub,
        path: path.map(str::to_string),
    };
    assert_eq!(at(3, None).number(), Some(3));
    assert_eq!(at(5, Some("m/44'/501'/5'")).number(), Some(5));
    assert_eq!(at(0, Some("m/44'/501'")).number(), Some(0));
    assert_eq!(at(0, Some(DEEP)).number(), None);
    assert_eq!(SeedSource::other_path(seed, BARE.into()).number(), None);
    assert!(at(3, None).is_at(seed, 3));
    assert!(!SeedSource::other_path(seed, DEEP.into()).is_at(seed, 0));
    assert!(!of_no_number("m/44'/501'/2'/0'"));
    assert!(!of_no_number("m/44'/501'/2'"));
    assert!(!of_no_number("m/44'/501'"));
    assert!(of_no_number(DEEP));
    assert!(of_no_number(BARE));
}

#[test]
fn add_wallet_takes_a_typed_path_into_the_phrases_account_and_keeps_no_words() {
    let mut data = empty();
    let seed = seed_of(ABANDON);
    let signers = typed("Deep", ABANDON, &[DEEP, BARE]);
    let taken = data.add_phrase_wallets("Savings", &seed, &signers).unwrap();
    assert_eq!(taken.len(), 2);

    // A new account, named as asked, with number 0 open and nothing at it.
    assert_eq!(data.seeds.len(), 1);
    let account = &data.seeds[0];
    assert_eq!(account.label, "Savings");
    assert!(!account.made_here);
    assert_eq!(account.subs.len(), 1);
    assert!(account.subs[0].opened.is_empty());

    for (id, path) in taken.iter().zip([DEEP, BARE]) {
        let wallet = record(&data, *id);
        assert_eq!(
            wallet.source,
            Some(SeedSource::other_path(account.id, path.into()))
        );
        assert!(matches!(wallet.kind, WalletKind::Keypair { .. }));
        // It signs with the key at its path.
        assert_eq!(wallet.signer().unwrap().pubkey(), key_at(ABANDON, path));
        assert_eq!(wallet.seed_kind(), None);
        let saved = serde_json::to_string(wallet).unwrap();
        assert!(!saved.contains("abandon"), "no words are kept");
    }
    assert_eq!(record(&data, taken[0]).label, "Deep 0");
}

#[test]
fn add_wallet_keeps_a_preset_path_standalone_with_its_words() {
    let mut data = empty();
    let seed = seed_of(ABANDON);
    let accounts = derive_batch(ABANDON, "", SOLANA_PATH_TEMPLATE, 0, 2).unwrap();
    let mut signers = NewSigner::from_seed_accounts("Hot", ABANDON, "", &accounts);
    signers.extend(typed("Short", ABANDON, &["m/44'/501'/4'"]));
    let before: Vec<WalletRecord> = signers.iter().map(|s| s.wallet.clone()).collect();
    let taken = data.add_phrase_wallets("Unused", &seed, &signers).unwrap();
    assert!(taken.is_empty());
    assert!(data.seeds.is_empty(), "no account is made");
    assert_eq!(data.wallets, before);
}

#[test]
fn add_wallet_puts_a_typed_path_in_the_account_already_here() {
    let (data, id, key, deep) = with_other_path();
    assert_eq!(data.seeds.len(), 1);
    assert_eq!(
        data.seeds[0].label, "Treasury",
        "the account keeps its name"
    );
    assert_eq!(record(&data, deep).source.as_ref().unwrap().seed, id);
    // Number 0's Key is still its Key, and the only one.
    assert_eq!(data.seed_wallet(id, 0, SeedKind::Key), Some(key));
    assert_eq!(data.default_wallet(id, 0), Some(key));

    // Another phrase does not mix in.
    let mut data = data;
    let zoo = seed_of(ZOO);
    let taken = data
        .add_phrase_wallets("Zoo", &zoo, &typed("Zoo deep", ZOO, &[DEEP]))
        .unwrap();
    assert_eq!(data.seeds.len(), 2);
    let zoo_id = data.seeds[1].id;
    assert_ne!(zoo_id, id);
    assert_eq!(
        record(&data, taken[0]).source.as_ref().unwrap().seed,
        zoo_id
    );
}

#[test]
fn add_wallet_refuses_a_wallet_already_here_or_not_of_the_phrase_and_changes_nothing() {
    let (mut data, ..) = with_other_path();
    let before = data.clone();
    let seed = seed_of(ABANDON);
    let again = typed("Again", ABANDON, &[DEEP]);
    assert!(data.add_phrase_wallets("X", &seed, &again).is_err());
    assert_eq!(
        (&data.wallets, &data.seeds),
        (&before.wallets, &before.seeds)
    );

    // Words of another phrase than the seed given.
    let zoo = typed("Zoo", ZOO, &[BARE]);
    assert!(matches!(
        data.add_phrase_wallets("X", &seed, &zoo),
        Err(RosterError::Derive(_))
    ));
    assert_eq!(
        (&data.wallets, &data.seeds),
        (&before.wallets, &before.seeds)
    );
}

#[test]
fn a_wallet_of_no_number_is_no_numbers_kind_default_or_export() {
    let (mut data, id, key, deep) = with_other_path();
    // Not number 0's, of any kind.
    for kind in [SeedKind::Key, SeedKind::Signer] {
        assert_ne!(data.seed_wallet(id, 0, kind), Some(deep));
    }
    // Number 0's default is its Key.
    assert_eq!(data.default_wallet(id, 0), Some(key));
    // Exported with number 0's keys: only the Key.
    let keys = exportable_sub(&data, id, 0).unwrap();
    let deep_address = record(&data, deep).address().unwrap();
    assert_eq!(keys.keys.len(), 1);
    assert!(keys
        .keys
        .iter()
        .all(|one| one.key != deep_address.to_bytes()));
    // A close is noted at no number.
    assert!(!data.closed_unnoted(deep));
    let seeds = data.seeds.clone();
    data.mark_closed(deep);
    assert_eq!(data.seeds, seeds);
    // Listed by its account and its path.
    assert_eq!(
        data.summary_of(record(&data, deep)),
        format!("Treasury · {DEEP}")
    );
}

#[test]
fn an_account_with_only_a_wallet_of_no_number_exports_nothing_from_number_0() {
    let mut data = empty();
    let seed = seed_of(ABANDON);
    data.add_phrase_wallets("Savings", &seed, &typed("Deep", ABANDON, &[DEEP]))
        .unwrap();
    let id = data.seeds[0].id;
    assert_eq!(data.default_wallet(id, 0), None);
    assert!(matches!(
        exportable_sub(&data, id, 0),
        Err(ShareError::NothingToShare(_))
    ));
}

#[test]
fn removing_the_account_keeps_or_removes_a_wallet_of_no_number() {
    let (mut kept, id, _, deep) = with_other_path();
    let mut gone = kept.clone();
    kept.remove_seed(id, SeedWallets::Keep).unwrap();
    let wallet = record(&kept, deep);
    assert_eq!(wallet.source, None);
    assert_eq!(wallet.signer().unwrap().pubkey(), key_at(ABANDON, DEEP));

    gone.remove_seed(id, SeedWallets::Remove).unwrap();
    assert!(gone.wallets.iter().all(|wallet| wallet.id != deep));
    assert!(gone.wallets.is_empty());
}
