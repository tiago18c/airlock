//! Where the list puts an account's wallets of no number (D23).

use super::*;
use solana_pubkey::Pubkey;
use wallet_core::{SeedMark, SeedSource, WalletRecord};

const DEEP: &str = "m/44'/501'/0'/0'/3'";

fn pk(n: u8) -> Pubkey {
    Pubkey::new_from_array([n; 32])
}

fn wallet(n: u8, class: WalletClass, contract: Option<WalletKind>) -> WalletSummary {
    WalletSummary {
        id: WalletId::new(),
        label: format!("Wallet {n}"),
        tags: Vec::new(),
        class,
        summary: String::new(),
        address: Some(pk(n)),
        wrong_key: false,
        contract,
        typed_signer: None,
        fee_payer: None,
        source: None,
        seed_kind: None,
        derivation_path: None,
        durable_nonce: None,
        nonce_network: None,
        default_path: None,
        on_device: None,
        device: None,
        offered: true,
        refill_fees: false,
    }
}

fn key_of(n: u8, seed: SeedId, sub: u32) -> WalletSummary {
    let mut key = wallet(n, WalletClass::Hot, None);
    key.source = Some(SeedSource {
        seed,
        sub,
        path: None,
    });
    key.seed_kind = Some(SeedKind::Key);
    key
}

/// A hot wallet of the account `seed` at `path`, of no number.
fn at_path(n: u8, seed: SeedId, path: &str) -> WalletSummary {
    let mut wallet = wallet(n, WalletClass::Hot, None);
    wallet.source = Some(SeedSource::other_path(seed, path.into()));
    wallet
}

fn treasury() -> SeedRecord {
    SeedRecord {
        id: SeedId::new(),
        label: "Treasury".into(),
        mark: SeedMark([0xa1; 16]),
        secret: None,
        made_here: false,
        subs: vec![
            SubAccount::from_key(0, pk(200)),
            SubAccount::from_key(1, pk(201)),
        ],
    }
}

fn account(list: &[Entry]) -> &AccountView {
    list.iter()
        .find_map(|entry| match entry {
            Entry::Account(account) => Some(account),
            Entry::Wallet { .. } => None,
        })
        .expect("an account")
}

#[test]
fn a_wallet_of_no_number_is_on_other_paths_and_not_under_number_0() {
    let treasury = treasury();
    let key = key_of(1, treasury.id, 0);
    let one = key_of(2, treasury.id, 1);
    let deep = at_path(3, treasury.id, DEEP);
    let bare = at_path(4, treasury.id, "m/0'/7'");
    // At a preset path it is of its number, as before.
    let mut short = wallet(5, WalletClass::Hot, None);
    short.source = Some(SeedSource {
        seed: treasury.id,
        sub: 1,
        path: Some("m/44'/501'/1'".into()),
    });
    let wallets = vec![deep.clone(), key.clone(), one, bare.clone(), short.clone()];
    let list = entries(&wallets, std::slice::from_ref(&treasury));

    // One entry: the account, where its first wallet (the deep one) was.
    assert_eq!(list.len(), 1);
    let account = account(&list);
    assert_eq!(account.other.wallets, [deep.clone(), bare.clone()]);
    let numbers: Vec<u32> = account.numbers.iter().map(|n| n.index).collect();
    assert_eq!(numbers, [0, 1], "no number is made for it");
    let own = account.own().unwrap();
    assert_eq!(own.kinds, [(SeedKind::Key, key)]);
    assert!(own.paths.is_empty());
    assert!(own.shown().all(|wallet| wallet.id != deep.id));
    assert_eq!(account.numbers[1].paths, [short]);
    // Its chip is its path.
    assert_eq!(compact_chip(&deep), DEEP);
}

#[test]
fn an_account_with_no_wallet_of_no_number_has_no_other_paths_card() {
    let treasury = treasury();
    let wallets = vec![key_of(1, treasury.id, 0)];
    let list = entries(&wallets, std::slice::from_ref(&treasury));
    assert!(account(&list).other.is_empty());
    assert_eq!(account(&list).other, OtherPaths::default());
}

#[test]
fn an_account_with_only_a_wallet_of_no_number_is_listed_with_it() {
    let treasury = treasury();
    let deep = at_path(3, treasury.id, DEEP);
    let hot = wallet(9, WalletClass::Hot, None);
    let wallets = vec![hot, deep.clone()];
    let list = entries(&wallets, std::slice::from_ref(&treasury));
    assert_eq!(list.len(), 2, "the standalone wallet, then the account");
    assert_eq!(list[1].holder(), Holder::Seed);
    let account = account(&list);
    assert_eq!(account.other.wallets, [deep]);
    assert!(account.numbers.iter().all(|n| n.shown().next().is_none()));
}

#[test]
fn a_signer_of_a_wallet_of_no_number_is_listed_after_it() {
    let treasury = treasury();
    let deep = at_path(3, treasury.id, DEEP);
    let signer = wallet(
        6,
        WalletClass::SmartContract,
        Some(WalletRecord::programmatic("Signer", pk(3), Some(deep.id)).kind),
    );
    let wallets = vec![deep.clone(), signer.clone()];
    let list = entries(&wallets, std::slice::from_ref(&treasury));
    assert_eq!(list.len(), 1, "the signer is no entry of its own");
    let other = &account(&list).other;
    assert_eq!(other.controlled, std::slice::from_ref(&signer));
    let shown: Vec<WalletId> = other.shown().map(|wallet| wallet.id).collect();
    assert_eq!(shown, [deep.id, signer.id]);
    assert!(account(&list)
        .own()
        .is_none_or(|own| own.controlled.is_empty()));
}

#[test]
fn current_is_on_the_other_paths_header_or_the_folded_accounts() {
    let treasury = treasury();
    let key = key_of(1, treasury.id, 0);
    let deep = at_path(3, treasury.id, DEEP);
    let wallets = vec![key.clone(), deep.clone()];
    let list = entries(&wallets, std::slice::from_ref(&treasury));
    let account = account(&list);

    let acting = format!("Acting as its wallet at {DEEP}");
    assert_eq!(
        account.other.current_title(Some(deep.id)),
        Some(acting.clone())
    );
    // Open, the account's header does not carry it, nor number 0's.
    assert_eq!(account.current_title(Some(deep.id), false), None);
    assert_eq!(account.own().unwrap().current_title(Some(deep.id)), None);
    // Folded, the account's header does.
    assert_eq!(account.current_title(Some(deep.id), true), Some(acting));
    // Acting as the Key, the Other paths card does not.
    assert_eq!(account.other.current_title(Some(key.id)), None);
    assert_eq!(account.other.current_title(None), None);
}

#[test]
fn the_other_paths_card_folds_under_a_key_of_its_own() {
    let seed = SeedId::new();
    let key = other_fold_key(seed);
    assert_ne!(key, fold_key(seed, None));
    assert_ne!(key, fold_key(seed, Some(0)));
    assert!(key.starts_with(&seed.to_string()));
}
