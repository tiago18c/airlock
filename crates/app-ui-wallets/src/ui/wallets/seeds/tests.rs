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
        offered: true,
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
        controlled: Vec::new(),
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
        controlled: Vec::new(),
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

/// A programmatic signer whose authority is the wallet `key`.
fn signer_of(n: u8, key: &WalletSummary) -> WalletSummary {
    let kind = WalletRecord::programmatic("Signer", key.address.unwrap(), Some(key.id)).kind;
    wallet(n, WalletClass::SmartContract, Some(kind))
}

/// A Vector · Ed25519 wallet held by `authority`.
fn vector_of(n: u8, authority: wallet_core::Authority) -> WalletSummary {
    let kind = WalletRecord::vector(
        "Vector",
        SchemeId::Ed25519,
        wallet_core::vector::PROGRAM_ID,
        pk(n).to_bytes().to_vec(),
        authority,
    )
    .kind;
    wallet(n, WalletClass::SmartContract, Some(kind))
}

/// The ids under each entry that is a wallet, by the entry's id.
fn nested(list: &[Entry]) -> Vec<(WalletId, Vec<WalletId>)> {
    list.iter()
        .filter_map(|entry| match entry {
            Entry::Wallet { wallet, under } => {
                Some((wallet.id, under.iter().map(|w| w.id).collect()))
            }
            Entry::Account(_) => None,
        })
        .collect()
}

#[test]
fn a_signer_is_listed_under_the_standalone_key_that_controls_it() {
    let ledger = wallet(1, WalletClass::Hardware, None);
    let signer = signer_of(2, &ledger);
    let list = entries(&[ledger.clone(), signer.clone()], &[]);
    assert_eq!(nested(&list), [(ledger.id, vec![signer.id])]);
    assert_eq!(list[0].holder(), Holder::Hardware);
}

#[test]
fn a_vector_ed25519_wallet_is_listed_under_its_key() {
    let hot = wallet(1, WalletClass::Hot, None);
    let offline = wallet(2, WalletClass::Offline, None);
    let vector = vector_of(3, wallet_core::Authority::Wallet { wallet: hot.id });
    let held_offline = vector_of(4, wallet_core::Authority::Wallet { wallet: offline.id });
    let list = entries(
        &[
            hot.clone(),
            offline.clone(),
            vector.clone(),
            held_offline.clone(),
        ],
        &[],
    );
    assert_eq!(
        nested(&list),
        [
            (hot.id, vec![vector.id]),
            (offline.id, vec![held_offline.id])
        ]
    );
}

#[test]
fn a_vector_wallet_that_holds_its_key_or_has_it_elsewhere_stays_an_entry() {
    let hot = wallet(1, WalletClass::Hot, None);
    let held = vector_of(
        2,
        wallet_core::Authority::Held {
            secret: wallet_core::SecretBytes(Vec::new()),
            next_leaf: 0,
        },
    );
    let outside = vector_of(3, wallet_core::Authority::Outside);
    let list = entries(&[hot.clone(), held.clone(), outside.clone()], &[]);
    assert_eq!(
        nested(&list),
        [(hot.id, vec![]), (held.id, vec![]), (outside.id, vec![])]
    );
    assert_eq!(chip_of(&held), "vector");
}

#[test]
fn a_signer_whose_authority_is_not_here_stays_an_entry() {
    let hot = wallet(1, WalletClass::Hot, None);
    // Its authority wallet was removed, or never was in this vault.
    let gone = wallet(9, WalletClass::Hot, None);
    let orphan = signer_of(2, &gone);
    let outside = wallet(
        3,
        WalletClass::SmartContract,
        Some(WalletRecord::programmatic("Signer", pk(7), None).kind),
    );
    // A multisig holds no key, so a signer it would be the authority of is
    // listed on its own.
    let multisig = wallet(4, WalletClass::SmartContract, Some(signer_kind(8)));
    let of_contract = signer_of(5, &multisig);
    let wallets = [
        hot.clone(),
        orphan.clone(),
        outside.clone(),
        multisig.clone(),
        of_contract.clone(),
    ];
    let list = entries(&wallets, &[]);
    let ids: Vec<WalletId> = nested(&list).into_iter().map(|(id, _)| id).collect();
    assert_eq!(
        ids,
        [hot.id, orphan.id, outside.id, multisig.id, of_contract.id]
    );
    assert!(nested(&list).iter().all(|(_, under)| under.is_empty()));
    assert_eq!(list[1].holder(), Holder::Signer);
}

#[test]
fn a_signer_of_an_accounts_key_that_is_not_its_kind_goes_under_the_account() {
    let treasury = seed("Treasury", vec![sub(0), sub(1)]);
    let key = of(
        wallet(1, WalletClass::Hot, None),
        treasury.id,
        0,
        Some(SeedKind::Key),
    );
    let payroll = of(
        wallet(2, WalletClass::Hot, None),
        treasury.id,
        1,
        Some(SeedKind::Key),
    );
    let custom = of(wallet(3, WalletClass::Hot, None), treasury.id, 1, None);
    // Added by hand, before the account was: no account's kind.
    let early = signer_of(4, &payroll);
    let vector = vector_of(5, wallet_core::Authority::Wallet { wallet: key.id });
    let hot = wallet(6, WalletClass::Hot, None);
    let wallets = vec![
        early.clone(),
        key,
        payroll,
        custom.clone(),
        vector.clone(),
        hot.clone(),
    ];
    let list = entries(&wallets, std::slice::from_ref(&treasury));

    let holders: Vec<Holder> = list.iter().map(Entry::holder).collect();
    assert_eq!(holders, [Holder::Seed, Holder::Key]);
    let Entry::Account(account) = &list[0] else {
        panic!("an account");
    };
    assert_eq!(account.numbers[0].controlled, [vector]);
    assert_eq!(account.numbers[1].paths, [custom]);
    assert_eq!(account.numbers[1].controlled, [early]);
}

#[test]
fn the_filter_keeps_what_is_nested_with_its_entry() {
    let hot = wallet(1, WalletClass::Hot, None);
    let ledger = wallet(2, WalletClass::Hardware, None);
    let signer = signer_of(3, &ledger);
    let list = entries(&[hot, ledger.clone(), signer.clone()], &[]);
    let hardware: Vec<&Entry> = list
        .iter()
        .filter(|entry| entry.holder() == Holder::Hardware)
        .collect();
    assert_eq!(hardware.len(), 1);
    let Entry::Wallet { wallet, under } = hardware[0] else {
        panic!("a wallet");
    };
    assert_eq!((wallet.id, under.len()), (ledger.id, 1));
    assert_eq!(under[0].id, signer.id);
    // A nested signer is no entry, so the filter offers no "signer".
    assert!(list.iter().all(|entry| entry.holder() != Holder::Signer));
}

#[test]
fn an_entry_stands_where_it_was_added_and_what_is_under_it_keeps_its_order() {
    // Added before their key, and a wallet in between.
    let ledger = wallet(1, WalletClass::Hardware, None);
    let second = vector_of(2, wallet_core::Authority::Wallet { wallet: ledger.id });
    let multisig = wallet(3, WalletClass::SmartContract, Some(signer_kind(8)));
    let first = signer_of(4, &ledger);
    let wallets = [
        second.clone(),
        multisig.clone(),
        ledger.clone(),
        first.clone(),
    ];
    let list = entries(&wallets, &[]);
    assert_eq!(
        nested(&list),
        [
            (multisig.id, vec![]),
            (ledger.id, vec![second.id, first.id])
        ]
    );
}

/// Treasury with a Key and a Signer at number 0, and a Key at number 1.
fn treasury_with_signer(default: Option<SeedKind>) -> (AccountView, [WalletSummary; 3]) {
    let mut zero = sub(0);
    zero.default = default;
    let treasury = seed("Treasury", vec![zero, sub(1)]);
    let key = of(
        wallet(2, WalletClass::Hot, None),
        treasury.id,
        0,
        Some(SeedKind::Key),
    );
    let signer = of(
        wallet(6, WalletClass::SmartContract, Some(signer_kind(2))),
        treasury.id,
        0,
        Some(SeedKind::Signer),
    );
    let payroll = of(
        wallet(4, WalletClass::Hot, None),
        treasury.id,
        1,
        Some(SeedKind::Key),
    );
    let list = entries(
        &[key.clone(), signer.clone(), payroll.clone()],
        std::slice::from_ref(&treasury),
    );
    let Entry::Account(account) = list[0].clone() else {
        panic!("an account");
    };
    (account, [key, signer, payroll])
}

#[test]
fn the_card_whose_number_holds_the_current_wallet_carries_current() {
    let (account, [key, signer, payroll]) = treasury_with_signer(None);
    let own = account.own().unwrap();
    let one = &account.numbers[1];

    // The default wallet: the chip says so, and only number 0's card has it.
    assert_eq!(
        own.current_title(Some(key.id)).as_deref(),
        Some(CURRENT_DEFAULT)
    );
    assert_eq!(one.current_title(Some(key.id)), None);
    // Another of its wallets: the chip's tip says which.
    assert_eq!(
        own.current_title(Some(signer.id)).as_deref(),
        Some("Acting as its Signer")
    );
    // A sub-account's wallet: its own card has it, not the account's header,
    // until the account is collapsed and the sub-account's card hidden.
    assert_eq!(
        one.current_title(Some(payroll.id)).as_deref(),
        Some(CURRENT_DEFAULT)
    );
    assert_eq!(account.current_title(Some(payroll.id), false), None);
    assert_eq!(
        account.current_title(Some(payroll.id), true).as_deref(),
        Some("Acting as sub-account 1: its default wallet")
    );
    assert_eq!(account.current_title(None, true), None);
}

#[test]
fn a_collapsed_card_shows_its_default_wallet_even_when_it_is_not_the_key() {
    let (account, [key, signer, _]) = treasury_with_signer(None);
    assert_eq!(
        account.own().unwrap().collapsed_wallet().map(|w| w.id),
        Some(key.id)
    );

    let (account, [_, signer_chosen, _]) = treasury_with_signer(Some(SeedKind::Signer));
    let own = account.own().unwrap();
    assert_ne!(signer.id, signer_chosen.id);
    assert_eq!(own.collapsed_wallet().map(|w| w.id), Some(signer_chosen.id));
    assert_eq!(compact_chip(own.collapsed_wallet().unwrap()), "Signer");

    // A number with only a wallet at a path of its own shows that one.
    let treasury = seed("Treasury", vec![sub(0)]);
    let at_path = of(wallet(9, WalletClass::Hot, None), treasury.id, 0, None);
    let list = entries(
        std::slice::from_ref(&at_path),
        std::slice::from_ref(&treasury),
    );
    let Entry::Account(account) = &list[0] else {
        panic!("an account");
    };
    let own = account.own().unwrap();
    assert_eq!(own.collapsed_wallet().map(|w| w.id), Some(at_path.id));
    assert_eq!(compact_chip(&at_path), "m/44'/501'/0'");
}

#[test]
fn the_plus_offers_keys_first_then_the_wallets_of_keys_here() {
    let (account, _) = treasury_with_signer(None);
    let own = account.own().unwrap();
    // Key and Signer are added, and no post-quantum key: the keys only.
    let keys: Vec<(Addable, bool)> = SEED_SCHEMES
        .into_iter()
        .map(|scheme| (Addable::Key(scheme), false))
        .collect();
    assert_eq!(own.to_add(false), keys);
    assert!(offers_add(&own.to_add(false), true, false));

    // With Vector wallets on, Vector · Ed25519 is the one wallet whose key
    // is here; a post-quantum scheme's waits for its key.
    let mut on = keys.clone();
    on.push((
        Addable::Wallet(SeedKind::Vector {
            scheme: SchemeId::Ed25519,
        }),
        false,
    ));
    assert_eq!(own.to_add(true), on);

    // Number 1 has its Key only: the keys, then the Signer.
    let one = &account.numbers[1];
    let mut expected = keys.clone();
    expected.push((Addable::Wallet(SeedKind::Signer), false));
    assert_eq!(one.to_add(false), expected);
    // Locked, or the phrase on another device: no +.
    assert!(!offers_add(&one.to_add(false), true, true));
    assert!(!offers_add(&one.to_add(false), false, false));
}

#[test]
fn an_added_key_leaves_the_plus_and_offers_its_vector_wallet_while_vector_is_on() {
    let mut zero = sub(0);
    zero.keep_key(SchemeId::Falcon512, vec![7; 897]);
    let number = NumberView {
        index: 0,
        sub: Some(zero),
        kinds: Vec::new(),
        paths: Vec::new(),
        controlled: Vec::new(),
    };
    let falcon = SeedKind::Vector {
        scheme: SchemeId::Falcon512,
    };
    // No Ed25519 key's wallet here: "Ed25519" is offered first, among the
    // keys.
    let off = number.to_add(false);
    assert_eq!(
        off,
        [
            (Addable::Wallet(SeedKind::Key), false),
            (Addable::Key(SchemeId::MlDsa44), false),
            (Addable::Key(SchemeId::Xmss), false),
            (Addable::Wallet(SeedKind::Signer), false),
        ]
    );
    assert_eq!(Addable::Wallet(SeedKind::Key).label(), "Ed25519");
    assert_eq!(Addable::Key(SchemeId::Xmss).label(), "XMSS");
    let on = number.to_add(true);
    assert!(on.contains(&(Addable::Wallet(falcon), false)));
    assert!(!on.contains(&(
        Addable::Wallet(SeedKind::Vector {
            scheme: SchemeId::MlDsa44
        }),
        false
    )));
    assert!(
        on.iter()
            .position(|(what, _)| *what == Addable::Key(SchemeId::Xmss))
            < on.iter()
                .position(|(what, _)| *what == Addable::Wallet(falcon))
    );
}

#[test]
fn a_closed_vector_wallet_is_listed_but_its_key_can_still_be_added() {
    let xmss = SeedKind::Vector {
        scheme: SchemeId::Xmss,
    };
    let closed = [(Addable::Wallet(xmss), true)];
    assert!(!offers_add(&closed, true, false));
    let mut zero = sub(0);
    zero.closed = vec![xmss];
    zero.keep_key(SchemeId::Xmss, vec![1; 41]);
    let number = NumberView {
        index: 0,
        sub: Some(zero),
        kinds: Vec::new(),
        paths: Vec::new(),
        controlled: Vec::new(),
    };
    let offered = number.to_add(true);
    if kinds_offered(true).contains(&xmss) {
        assert!(offered.contains(&(Addable::Wallet(xmss), true)));
    }
}

#[test]
fn a_number_lists_its_ed25519_key_then_each_added_key_with_its_vector_wallet_under_it() {
    let mut zero = sub(0);
    zero.keep_key(SchemeId::Xmss, vec![1; 41]);
    zero.keep_key(SchemeId::MlDsa44, vec![2; 1312]);
    let treasury = seed("Treasury", vec![zero]);
    let id = treasury.id;
    let vector = |n: u8, scheme: SchemeId| {
        of(
            wallet(n, WalletClass::SmartContract, Some(signer_kind(n))),
            id,
            0,
            Some(SeedKind::Vector { scheme }),
        )
    };
    let xmss = vector(10, SchemeId::Xmss);
    let falcon = vector(11, SchemeId::Falcon512);
    let ed_vector = vector(12, SchemeId::Ed25519);
    let signer = of(
        wallet(6, WalletClass::SmartContract, Some(signer_kind(2))),
        id,
        0,
        Some(SeedKind::Signer),
    );
    let key = of(
        wallet(2, WalletClass::Hot, None),
        id,
        0,
        Some(SeedKind::Key),
    );
    let custom = of(wallet(7, WalletClass::Hot, None), id, 0, None);
    let wallets = vec![
        xmss.clone(),
        falcon.clone(),
        ed_vector.clone(),
        custom.clone(),
        signer.clone(),
        key.clone(),
    ];
    let list = entries(&wallets, std::slice::from_ref(&treasury));
    let Entry::Account(account) = &list[0] else {
        panic!("an account");
    };
    let lines = account.own().unwrap().lines();
    let names: Vec<String> = lines
        .iter()
        .map(|line| match line {
            Line::Wallet { wallet, under_key } => {
                format!("{}{}", if *under_key { "  " } else { "" }, wallet.label)
            }
            Line::Key { scheme, vector, .. } => {
                format!(
                    "{} key{}",
                    scheme.label(),
                    if *vector { " +vector" } else { "" }
                )
            }
        })
        .collect();
    assert_eq!(
        names,
        [
            key.label.clone(),
            format!("  {}", signer.label),
            format!("  {}", ed_vector.label),
            "ML-DSA-44 key".to_string(),
            // Falcon-512's key was never added here: its wallet stands
            // alone, at its scheme's place.
            falcon.label.clone(),
            "XMSS key +vector".to_string(),
            format!("  {}", xmss.label),
            custom.label.clone(),
        ]
    );
    // A key is no wallet: it is never the default nor the collapsed line.
    let own = account.own().unwrap();
    assert_eq!(own.default_wallet().map(|w| w.id), Some(key.id));
    assert_eq!(own.collapsed_wallet().map(|w| w.id), Some(key.id));
    assert_eq!(own.shown().count(), 6);
}

#[test]
fn a_key_with_its_vector_wallet_here_says_so_and_cannot_be_removed() {
    let mut zero = sub(0);
    zero.keep_key(SchemeId::MlDsa44, vec![2; 1312]);
    let treasury = seed("Treasury", vec![zero]);
    let ml = of(
        wallet(10, WalletClass::SmartContract, Some(signer_kind(10))),
        treasury.id,
        0,
        Some(SeedKind::Vector {
            scheme: SchemeId::MlDsa44,
        }),
    );
    let list = entries(&[ml], std::slice::from_ref(&treasury));
    let Entry::Account(account) = &list[0] else {
        panic!("an account");
    };
    let key_line = account
        .own()
        .unwrap()
        .lines()
        .into_iter()
        .find(|line| matches!(line, Line::Key { .. }))
        .unwrap();
    // The row disables Remove key on `vector`; the vault refuses it too.
    assert!(matches!(key_line, Line::Key { vector: true, .. }));
}

#[test]
fn a_key_is_shown_by_its_hash_and_shortened_in_the_middle_on_a_phone() {
    let hash = SchemeId::MlDsa44.show_key(&[2; 1312]);
    assert_eq!(hash.len(), 64);
    let short = key_row::short_hash(&hash);
    assert_eq!(short, format!("{}…{}", &hash[..8], &hash[56..]));
    assert_eq!(
        compact_chip(&{
            let mut key = wallet(2, WalletClass::Hot, None);
            key.seed_kind = Some(SeedKind::Key);
            key
        }),
        "Ed25519"
    );
}
