use super::*;
use solana_pubkey::Pubkey;
use wallet_core::{SeedMark, SeedSource, WalletRecord};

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
        contract,
        fee_payer: None,
        source: None,
        seed_kind: None,
        derivation_path: None,
        durable_nonce: None,
        nonce_network: None,
        default_path: None,
        on_device: None,
        device: None,
    }
}

fn of(mut wallet: WalletSummary, seed: SeedId, sub: u32, kind: Option<SeedKind>) -> WalletSummary {
    wallet.source = Some(SeedSource {
        seed,
        sub,
        path: kind.is_none().then(|| format!("m/44'/501'/{sub}'")),
    });
    wallet.seed_kind = kind;
    wallet
}

fn sub(index: u32) -> SubAccount {
    SubAccount::from_key(index, pk(200 + index as u8))
}

fn seed(label: &str, subs: Vec<SubAccount>) -> SeedRecord {
    SeedRecord {
        id: SeedId::new(),
        label: label.into(),
        mark: SeedMark([0xa1; 16]),
        secret: None,
        made_here: false,
        subs,
    }
}

fn signer_kind(n: u8) -> WalletKind {
    WalletRecord::programmatic("Signer", pk(n), None).kind
}

#[test]
fn an_account_stands_where_its_first_wallet_was_added() {
    let treasury = seed("Treasury", vec![sub(0), sub(1)]);
    let hot = wallet(1, WalletClass::Hot, None);
    let key = of(
        wallet(2, WalletClass::Hot, None),
        treasury.id,
        0,
        Some(SeedKind::Key),
    );
    let offline = wallet(3, WalletClass::Offline, None);
    let payroll = of(
        wallet(4, WalletClass::Hot, None),
        treasury.id,
        1,
        Some(SeedKind::Key),
    );
    let wallets = vec![hot.clone(), key.clone(), offline.clone(), payroll.clone()];
    let list = entries(&wallets, std::slice::from_ref(&treasury));

    let holders: Vec<Holder> = list.iter().map(Entry::holder).collect();
    assert_eq!(holders, [Holder::Key, Holder::Seed, Holder::Offline]);
    let Entry::Account(account) = &list[1] else {
        panic!("an account");
    };
    let numbers: Vec<u32> = account.numbers.iter().map(|n| n.index).collect();
    assert_eq!(numbers, [0, 1]);
    assert_eq!(account.numbers[0].kinds, [(SeedKind::Key, key)]);
    assert_eq!(account.numbers[1].kinds, [(SeedKind::Key, payroll)]);
}

#[test]
fn kinds_are_in_their_order_and_a_wallet_at_a_path_of_its_own_is_apart() {
    let treasury = seed("Treasury", vec![sub(0)]);
    let falcon = SeedKind::Vector {
        scheme: SchemeId::Falcon512,
    };
    let vector = of(
        wallet(5, WalletClass::SmartContract, Some(signer_kind(9))),
        treasury.id,
        0,
        Some(falcon),
    );
    let signer = of(
        wallet(6, WalletClass::SmartContract, Some(signer_kind(2))),
        treasury.id,
        0,
        Some(SeedKind::Signer),
    );
    let key = of(
        wallet(2, WalletClass::Hot, None),
        treasury.id,
        0,
        Some(SeedKind::Key),
    );
    let custom = of(wallet(7, WalletClass::Hot, None), treasury.id, 0, None);
    let wallets = vec![vector, signer, custom.clone(), key];
    let list = entries(&wallets, std::slice::from_ref(&treasury));

    assert_eq!(list.len(), 1);
    let Entry::Account(account) = &list[0] else {
        panic!("an account");
    };
    let number = &account.numbers[0];
    let kinds: Vec<SeedKind> = number.kinds.iter().map(|(kind, _)| *kind).collect();
    assert_eq!(kinds, [SeedKind::Key, SeedKind::Signer, falcon]);
    assert_eq!(number.paths, [custom]);
    assert!(number.has(SeedKind::Key));
    assert!(!number.has(SeedKind::Vector {
        scheme: SchemeId::Xmss
    }));
}

#[test]
fn the_default_is_the_key_until_another_added_one_is_chosen() {
    let mut zero = sub(0);
    let treasury_id = SeedId::new();
    let key = of(
        wallet(2, WalletClass::Hot, None),
        treasury_id,
        0,
        Some(SeedKind::Key),
    );
    let signer = of(
        wallet(6, WalletClass::SmartContract, Some(signer_kind(2))),
        treasury_id,
        0,
        Some(SeedKind::Signer),
    );
    let number = |zero: &SubAccount, wallets: Vec<(SeedKind, WalletSummary)>| NumberView {
        index: 0,
        sub: Some(zero.clone()),
        kinds: wallets,
        paths: Vec::new(),
    };
    let only_key = vec![(SeedKind::Key, key.clone())];
    let both = vec![(SeedKind::Key, key), (SeedKind::Signer, signer)];

    assert_eq!(number(&zero, both.clone()).default_kind(), SeedKind::Key);
    zero.default = Some(SeedKind::Signer);
    assert_eq!(number(&zero, both).default_kind(), SeedKind::Signer);
    // Chosen, but not added here: the Key stands for it.
    assert_eq!(number(&zero, only_key).default_kind(), SeedKind::Key);
}

#[test]
fn a_closed_kind_is_closed_only_where_it_cannot_be_added_again() {
    let mut zero = sub(0);
    let xmss = SeedKind::Vector {
        scheme: SchemeId::Xmss,
    };
    let falcon = SeedKind::Vector {
        scheme: SchemeId::Falcon512,
    };
    zero.closed = vec![xmss, falcon];
    let number = NumberView {
        index: 0,
        sub: Some(zero),
        kinds: Vec::new(),
        paths: Vec::new(),
    };
    assert!(number.closed(xmss), "XMSS signs nothing it signed before");
    assert!(!number.closed(falcon), "a stateless key may come back");
    assert!(!number.closed(SeedKind::Key));
}

#[test]
fn an_account_with_its_phrase_elsewhere_may_start_at_a_sub_account() {
    let elsewhere = seed("Cold", vec![sub(2)]);
    let key = of(
        wallet(3, WalletClass::Offline, None),
        elsewhere.id,
        2,
        Some(SeedKind::Key),
    );
    let list = entries(&[key], std::slice::from_ref(&elsewhere));
    let Entry::Account(account) = &list[0] else {
        panic!("an account");
    };
    let numbers: Vec<u32> = account.numbers.iter().map(|n| n.index).collect();
    assert_eq!(numbers, [2]);
}

#[test]
fn an_account_with_no_wallet_comes_last_and_a_stray_source_stands_alone() {
    let empty = seed("New", vec![sub(0)]);
    let gone = SeedId::new();
    let stray = of(
        wallet(1, WalletClass::Hot, None),
        gone,
        0,
        Some(SeedKind::Key),
    );
    let hot = wallet(2, WalletClass::Hot, None);
    let list = entries(&[stray, hot], std::slice::from_ref(&empty));
    let holders: Vec<Holder> = list.iter().map(Entry::holder).collect();
    assert_eq!(holders, [Holder::Key, Holder::Key, Holder::Seed]);
}

#[test]
fn each_standalone_wallet_has_the_chip_of_what_holds_it() {
    assert_eq!(chip_of(&wallet(1, WalletClass::Hot, None)), "key");
    assert_eq!(chip_of(&wallet(1, WalletClass::Offline, None)), "offline");
    assert_eq!(chip_of(&wallet(1, WalletClass::Hardware, None)), "hardware");
    assert_eq!(
        chip_of(&wallet(1, WalletClass::SmartContract, Some(signer_kind(3)))),
        "signer"
    );
    let vector = WalletRecord::vector(
        "Vector",
        SchemeId::Ed25519,
        wallet_core::vector::PROGRAM_ID,
        pk(4).to_bytes().to_vec(),
        wallet_core::Authority::Wallet {
            wallet: WalletId::new(),
        },
    );
    assert_eq!(
        chip_of(&wallet(1, WalletClass::SmartContract, Some(vector.kind))),
        "vector"
    );
}

#[test]
fn vector_kinds_are_offered_only_while_vector_wallets_are() {
    assert_eq!(kinds_offered(false), [SeedKind::Key, SeedKind::Signer]);
    let on = kinds_offered(true);
    assert_eq!(
        &on[..3],
        [
            SeedKind::Key,
            SeedKind::Signer,
            SeedKind::Vector {
                scheme: SchemeId::Ed25519
            }
        ]
    );
    assert!(on.contains(&SeedKind::Vector {
        scheme: SchemeId::MlDsa44
    }));
    assert!(!on.contains(&SeedKind::Vector {
        scheme: SchemeId::Winternitz
    }));
}
