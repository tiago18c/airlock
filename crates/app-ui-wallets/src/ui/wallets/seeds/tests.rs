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

    assert_eq!(
        number(&zero, both.clone()).default_kind(),
        Some(SeedKind::Key)
    );
    zero.default = Some(SeedKind::Signer);
    assert_eq!(number(&zero, both).default_kind(), Some(SeedKind::Signer));
    // Chosen, but not added here: the Key stands for it.
    assert_eq!(number(&zero, only_key).default_kind(), Some(SeedKind::Key));
    assert_eq!(number(&zero, Vec::new()).default_kind(), None);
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
fn vector_kinds_are_offered_after_the_key_and_its_signer() {
    let on = kinds_offered();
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
        Some("Acting as its programmatic signer")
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

/// The wallet a folded card's header shows, when it shows a row.
fn folded_head(number: &NumberView) -> Option<WalletId> {
    match number.folded() {
        Folded::Row(row) => row.head().map(|(_, wallet)| wallet.id),
        Folded::Wallet(wallet) => Some(wallet.id),
        Folded::Nothing => None,
    }
}

#[test]
fn a_folded_card_shows_the_header_of_the_row_that_holds_its_default() {
    let (account, [key, signer, _]) = treasury_with_signer(None);
    assert_eq!(folded_head(account.own().unwrap()), Some(key.id));

    let (account, [_, signer_chosen, _]) = treasury_with_signer(Some(SeedKind::Signer));
    let own = account.own().unwrap();
    assert_ne!(signer.id, signer_chosen.id);
    assert_eq!(folded_head(own), Some(signer_chosen.id));
    let Folded::Row(row) = own.folded() else {
        panic!("a row");
    };
    assert!(row.number_default);
    let words: Vec<String> = row.head_chips().into_iter().map(|chip| chip.word).collect();
    assert_eq!(words, ["EPS · Ed25519"]);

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
    assert_eq!(folded_head(own), Some(at_path.id));
    assert_eq!(compact_chip(&at_path), "m/44'/501'/0'");

    // Only a post-quantum key with no wallet: nothing, since a key is
    // never a default.
    let mut zero = sub(0);
    zero.keep_key(SchemeId::Falcon512, vec![3; 897]);
    let treasury = seed("Treasury", vec![zero]);
    let list = entries(&[], std::slice::from_ref(&treasury));
    let Entry::Account(account) = &list[0] else {
        panic!("an account");
    };
    assert_eq!(account.own().unwrap().folded(), Folded::Nothing);
}

#[test]
fn the_plus_offers_keys_first_then_the_wallets_of_keys_here() {
    let (account, _) = treasury_with_signer(None);
    let own = account.own().unwrap();
    // Key and Signer are added, and no post-quantum key: the keys, then
    // Vector · Ed25519, the one wallet whose key is here. A post-quantum
    // scheme's waits for its key.
    let keys: Vec<(Addable, bool)> = SEED_SCHEMES
        .into_iter()
        .map(|scheme| (Addable::Key(scheme), false))
        .collect();
    let ed25519 = (
        Addable::Wallet(SeedKind::Vector {
            scheme: SchemeId::Ed25519,
        }),
        false,
    );
    let mut expected = keys.clone();
    expected.push(ed25519);
    assert_eq!(own.to_add(), expected);
    assert!(offers_add(&own.to_add(), true, false));

    // Number 1 has its Key only: the keys, then the Signer and Vector ·
    // Ed25519.
    let one = &account.numbers[1];
    let mut expected = keys.clone();
    expected.push((Addable::Wallet(SeedKind::Signer), false));
    expected.push(ed25519);
    assert_eq!(one.to_add(), expected);
    // Locked, or the phrase on another device: no +.
    assert!(!offers_add(&one.to_add(), true, true));
    assert!(!offers_add(&one.to_add(), false, false));
}

#[test]
fn an_added_key_leaves_the_plus_and_offers_its_vector_wallet() {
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
    let on = number.to_add();
    assert_eq!(
        on[..5],
        [
            (Addable::Wallet(SeedKind::Key), false),
            (Addable::Key(SchemeId::MlDsa44), false),
            (Addable::Key(SchemeId::Xmss), false),
            (Addable::Key(SchemeId::Mayo2), false),
            (Addable::Wallet(SeedKind::Signer), false),
        ]
    );
    assert_eq!(Addable::Wallet(SeedKind::Key).label(), "Ed25519");
    assert_eq!(Addable::Key(SchemeId::Xmss).label(), "XMSS");
    assert_eq!(Addable::Key(SchemeId::Mayo2).label(), "MAYO-2");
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
    let offered = number.to_add();
    if kinds_offered().contains(&xmss) {
        assert!(offered.contains(&(Addable::Wallet(xmss), true)));
    }
}

/// What a key's own line shows: the address an ML-DSA-44 key signs for
/// itself, the SHA-256 of any other key.
fn key_named_by(row: &KeyRowView) -> &'static str {
    let public = row.public.as_deref().expect("a key's line has its key");
    match row.scheme.key_address(public) {
        Some(_) => "address",
        None => "SHA-256",
    }
}

/// A number's rows and lines, one string each: a row's header as its
/// chips, its wallet's name and `default` where it is the number's, then
/// the lines inside it, a step in; then the lines after the rows.
fn layout(number: &NumberView) -> Vec<String> {
    let mut out = Vec::new();
    for row in number.rows() {
        let chips: Vec<String> = row.head_chips().into_iter().map(|chip| chip.word).collect();
        let head = match row.head() {
            Some((_, wallet)) => wallet.label.clone(),
            None => key_named_by(&row).into(),
        };
        let default = if row.number_default { " default" } else { "" };
        out.push(format!("[{}] {head}{default}", chips.join(" ")));
        for line in row.inside() {
            out.push(match line {
                RowLine::Wallet { wallet, chips } => {
                    let chips: Vec<String> = chips.into_iter().map(|chip| chip.word).collect();
                    format!("  [{}] {}", chips.join(" "), wallet.label)
                }
                RowLine::Key => format!("  [{}] {}", row.scheme.label(), key_named_by(&row)),
            });
        }
    }
    for wallet in number.loose() {
        out.push(format!("{} {}", compact_chip(&wallet), wallet.label));
    }
    out
}

/// Number 0 of Treasury with every kind but Falcon-512's key, chosen as
/// `zero` says, and a wallet at a path of its own.
fn every_kind(zero: SubAccount) -> (NumberView, Vec<WalletSummary>) {
    let treasury = seed("Treasury", vec![zero]);
    let id = treasury.id;
    let vector = |n: u8, scheme: SchemeId| {
        let mut wallet = of(
            wallet(n, WalletClass::SmartContract, Some(signer_kind(n))),
            id,
            0,
            Some(SeedKind::Vector { scheme }),
        );
        wallet.label = format!("Vector {}", scheme.label());
        wallet
    };
    let xmss = vector(10, SchemeId::Xmss);
    let falcon = vector(11, SchemeId::Falcon512);
    let ed_vector = vector(12, SchemeId::Ed25519);
    let mut signer = of(
        wallet(6, WalletClass::SmartContract, Some(signer_kind(2))),
        id,
        0,
        Some(SeedKind::Signer),
    );
    signer.label = "Signer".into();
    let mut key = of(
        wallet(2, WalletClass::Hot, None),
        id,
        0,
        Some(SeedKind::Key),
    );
    key.label = "Key".into();
    let mut custom = of(wallet(7, WalletClass::Hot, None), id, 0, None);
    custom.label = "Custom".into();
    let wallets = vec![xmss, falcon, ed_vector, custom, signer, key];
    let list = entries(&wallets, std::slice::from_ref(&treasury));
    let Entry::Account(account) = &list[0] else {
        panic!("an account");
    };
    (account.own().unwrap().clone(), wallets)
}

fn pq_keys() -> SubAccount {
    let mut zero = sub(0);
    zero.keep_key(SchemeId::Xmss, vec![1; 41]);
    zero.keep_key(SchemeId::MlDsa44, vec![2; 1312]);
    zero
}

#[test]
fn a_number_has_one_row_per_key_with_that_keys_wallets_inside() {
    let (own, _) = every_kind(pq_keys());
    assert_eq!(
        layout(&own),
        [
            "[Ed25519] Key default",
            "  [EPS · Ed25519] Signer",
            "  [Vector · Ed25519] Vector Ed25519",
            // Its recovery phrase is on another device, so its wallet is
            // not here: the header is the key, by its address.
            "[ML-DSA-44] address",
            // Falcon-512's key was never added here: its Vector wallet
            // heads its row, with no key line inside.
            "[Vector · Falcon-512] Vector Falcon-512",
            // Its Vector wallet heads the row; the key's line is inside.
            "[Vector · XMSS] Vector XMSS",
            "  [XMSS] SHA-256",
            "m/44'/501'/0' Custom",
        ]
    );
    assert_eq!(own.shown().count(), 6);
    assert_eq!(own.default_choices(), 3);
}

#[test]
fn the_ed25519_row_shows_the_wallet_chosen_for_it_and_the_numbers_default_moves_with_it() {
    let mut zero = pq_keys();
    zero.choose_key_default(SeedKind::Signer, &[SeedKind::Key, SeedKind::Signer]);
    let (own, wallets) = every_kind(zero);
    assert_eq!(
        layout(&own)[..3],
        [
            "[EPS · Ed25519] Signer default",
            "  [Ed25519] Key",
            "  [Vector · Ed25519] Vector Ed25519",
        ]
    );
    let signer = wallets.iter().find(|w| w.label == "Signer").unwrap();
    assert_eq!(own.default_wallet().map(|w| w.id), Some(signer.id));

    // The number's default chosen on another key: the Ed25519 row keeps
    // its own default, and `default` moves to that key's row.
    let mut zero = pq_keys();
    zero.choose_key_default(SeedKind::Signer, &[SeedKind::Key, SeedKind::Signer]);
    zero.choose_default(Some(SeedKind::Vector {
        scheme: SchemeId::Xmss,
    }));
    let (own, _) = every_kind(zero);
    let rows = layout(&own);
    assert_eq!(rows[0], "[EPS · Ed25519] Signer");
    assert_eq!(rows[5], "[Vector · XMSS] Vector XMSS default");
}

#[test]
fn a_row_whose_chosen_default_was_removed_falls_back_to_the_keys_own_wallet() {
    let mut zero = sub(0);
    zero.choose_default(Some(SeedKind::Vector {
        scheme: SchemeId::Ed25519,
    }));
    let (own, _) = every_kind(zero.clone());
    assert_eq!(layout(&own)[0], "[Vector · Ed25519] Vector Ed25519 default");

    let treasury = seed("Treasury", vec![zero]);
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
    let list = entries(
        &[key.clone(), signer.clone()],
        std::slice::from_ref(&treasury),
    );
    let Entry::Account(account) = &list[0] else {
        panic!("an account");
    };
    let own = account.own().unwrap();
    assert_eq!(
        layout(own),
        [
            format!("[Ed25519] {} default", key.label),
            format!("  [EPS · Ed25519] {}", signer.label),
        ]
    );

    // Its own wallet gone too: the first wallet of the row heads it.
    let list = entries(
        std::slice::from_ref(&signer),
        std::slice::from_ref(&treasury),
    );
    let Entry::Account(account) = &list[0] else {
        panic!("an account");
    };
    assert_eq!(
        layout(account.own().unwrap()),
        [format!("[EPS · Ed25519] {} default", signer.label)]
    );
}

#[test]
fn a_wallet_the_keys_own_wallet_controls_is_inside_its_row_and_never_its_default() {
    let treasury = seed("Treasury", vec![sub(0)]);
    let key = of(
        wallet(2, WalletClass::Hot, None),
        treasury.id,
        0,
        Some(SeedKind::Key),
    );
    let custom = of(wallet(7, WalletClass::Hot, None), treasury.id, 0, None);
    let by_key = wallet(
        8,
        WalletClass::SmartContract,
        Some(WalletRecord::programmatic("Signer", pk(2), Some(key.id)).kind),
    );
    let by_custom = wallet(
        9,
        WalletClass::SmartContract,
        Some(WalletRecord::programmatic("Signer", pk(7), Some(custom.id)).kind),
    );
    let list = entries(
        &[
            key.clone(),
            custom.clone(),
            by_key.clone(),
            by_custom.clone(),
        ],
        std::slice::from_ref(&treasury),
    );
    let Entry::Account(account) = &list[0] else {
        panic!("an account");
    };
    let own = account.own().unwrap();
    assert_eq!(
        layout(own),
        [
            format!("[Ed25519] {} default", key.label),
            format!("  [signer] {}", by_key.label),
            format!("m/44'/501'/0' {}", custom.label),
            format!("signer {}", by_custom.label),
        ]
    );
    assert_eq!(own.default_choices(), 1);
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
    let list = entries(std::slice::from_ref(&ml), std::slice::from_ref(&treasury));
    let Entry::Account(account) = &list[0] else {
        panic!("an account");
    };
    let rows = account.own().unwrap().rows();
    // The row disables Remove key while its Vector wallet is here; the
    // vault refuses it too.
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].wallets,
        [(
            SeedKind::Vector {
                scheme: SchemeId::MlDsa44
            },
            ml
        )]
    );
    assert_eq!(rows[0].inside(), [RowLine::Key]);
    // The account's own default is that Vector wallet.
    assert!(rows[0].number_default);
}

/// The wallet at the address the ML-DSA-44 key `public` signs for itself,
/// of number 0 of `seed`.
fn own_wallet(n: u8, seed: SeedId, public: &[u8]) -> WalletSummary {
    let (address, bump) = wallet_core::typed_signer_address(SchemeId::MlDsa44, public).unwrap();
    let mut own = of(
        wallet(n, WalletClass::Hot, None),
        seed,
        0,
        Some(SeedKind::TypedSigner {
            scheme: SchemeId::MlDsa44,
        }),
    );
    own.label = "Treasury · ML-DSA-44".into();
    own.address = Some(address);
    own.typed_signer = Some(wallet_core::TypedKey {
        scheme: SchemeId::MlDsa44,
        key: wallet_core::PublicBytes(public.to_vec()),
        bump,
    });
    own
}

#[test]
fn an_ml_dsa_44_key_is_its_wallet_and_has_no_line_of_its_own() {
    let typed = SeedKind::TypedSigner {
        scheme: SchemeId::MlDsa44,
    };
    let vector_kind = SeedKind::Vector {
        scheme: SchemeId::MlDsa44,
    };
    let public = vec![2; 1312];
    let mut zero = sub(0);
    zero.keep_key(SchemeId::MlDsa44, public.clone());
    zero.keep_key(SchemeId::Falcon512, vec![7; 897]);
    let treasury = seed("Treasury", vec![zero]);
    let own = own_wallet(20, treasury.id, &public);
    let mut vector = of(
        wallet(10, WalletClass::SmartContract, Some(signer_kind(10))),
        treasury.id,
        0,
        Some(vector_kind),
    );
    vector.label = "Vector ML-DSA-44".into();

    // The key alone: one line, its wallet's, led by the scheme's chip. No
    // line names the key by its SHA-256.
    let list = entries(std::slice::from_ref(&own), std::slice::from_ref(&treasury));
    let Entry::Account(account) = &list[0] else {
        panic!("an account");
    };
    let number = account.own().unwrap();
    assert_eq!(
        layout(number),
        [
            "[ML-DSA-44] Treasury · ML-DSA-44 default",
            // A key with no address keeps its line, by its hash.
            "[Falcon-512] SHA-256",
        ]
    );
    let row = &number.rows()[0];
    assert!(row.has_own_wallet());
    assert_eq!(row.head().map(|(kind, _)| kind), Some(typed));
    assert!(row.inside().is_empty());
    // The + lists neither the key nor its wallet again, and offers the
    // key's Vector wallet.
    let on: Vec<Addable> = number.to_add().into_iter().map(|(what, _)| what).collect();
    assert!(!on.contains(&Addable::Key(SchemeId::MlDsa44)));
    assert!(!on.contains(&Addable::Wallet(typed)));
    assert!(on.contains(&Addable::Wallet(vector_kind)));

    // With its Vector wallet: the two wallets, the key's own first, and
    // still no line for the key.
    let both = [vector.clone(), own.clone()];
    let list = entries(&both, std::slice::from_ref(&treasury));
    let Entry::Account(account) = &list[0] else {
        panic!("an account");
    };
    assert_eq!(
        layout(account.own().unwrap())[..2],
        [
            "[ML-DSA-44] Treasury · ML-DSA-44 default",
            "  [Vector · ML-DSA-44] Vector ML-DSA-44",
        ]
    );
    // The Vector wallet chosen to stand for the key: it heads the row, and
    // the key's own wallet is the line inside.
    let mut chosen = treasury.clone();
    chosen.subs[0].choose_key_default(vector_kind, &[typed, vector_kind]);
    let list = entries(&both, std::slice::from_ref(&chosen));
    let Entry::Account(account) = &list[0] else {
        panic!("an account");
    };
    assert_eq!(
        layout(account.own().unwrap())[..2],
        [
            "[Vector · ML-DSA-44] Vector ML-DSA-44 default",
            "  [ML-DSA-44] Treasury · ML-DSA-44",
        ]
    );
}

#[test]
fn the_plus_has_one_ml_dsa_44_entry_whether_or_not_the_key_is_here() {
    let typed = SeedKind::TypedSigner {
        scheme: SchemeId::MlDsa44,
    };
    let number = |zero: SubAccount| NumberView {
        index: 0,
        sub: Some(zero),
        kinds: Vec::new(),
        paths: Vec::new(),
        controlled: Vec::new(),
    };
    let named = |number: &NumberView| -> Vec<(Addable, String)> {
        number
            .to_add()
            .into_iter()
            .map(|(what, _)| (what, what.label()))
            .filter(|(_, label)| label.contains("ML-DSA-44"))
            .collect()
    };
    // No key yet: the key, which comes with its wallet.
    let none = number(sub(0));
    assert_eq!(
        named(&none),
        [(Addable::Key(SchemeId::MlDsa44), "ML-DSA-44".to_string())]
    );
    // The key here without its wallet, as an account whose words were
    // just typed in may be for a moment: the wallet, in the key's place
    // and under the key's name, then the key's Vector wallet.
    let mut zero = sub(0);
    zero.keep_key(SchemeId::MlDsa44, vec![2; 1312]);
    let alone = number(zero);
    assert_eq!(
        named(&alone),
        [
            (Addable::Wallet(typed), "ML-DSA-44".to_string()),
            (
                Addable::Wallet(SeedKind::Vector {
                    scheme: SchemeId::MlDsa44
                }),
                "Vector · ML-DSA-44".to_string()
            ),
        ]
    );
    // Both are listed among the keys, and say the wallet comes with it.
    for what in [Addable::Key(SchemeId::MlDsa44), Addable::Wallet(typed)] {
        assert!(number::is_key_offer(what), "{what:?}");
        assert!(number::key_offer_title(what)
            .contains("and its wallet at the address it signs for itself"));
    }
    assert!(!number::key_offer_title(Addable::Key(SchemeId::Falcon512)).contains("wallet"));
    // "own address" is no entry any more.
    assert!(none
        .to_add()
        .iter()
        .chain(&alone.to_add())
        .all(|(what, _)| !what.label().contains("own address")));
}

#[test]
fn a_key_is_shown_by_its_hash_and_shortened_in_the_middle_on_a_phone() {
    let hash = SchemeId::Falcon512.show_key(&[2; 897]);
    assert_eq!(hash.len(), 64);
    let short = key_row::short_hash(&hash);
    assert_eq!(short, format!("{}…{}", &hash[..8], &hash[56..]));
    // An ML-DSA-44 key is shown by the address it signs for itself.
    let (address, _) = wallet_core::typed_signer_address(SchemeId::MlDsa44, &[2; 1312]).unwrap();
    assert_eq!(SchemeId::MlDsa44.show_key(&[2; 1312]), address.to_string());
    assert!(key_chip(SchemeId::MlDsa44)
        .title
        .starts_with("ML-DSA-44 key, by the address it signs for itself (SIMD-0759)."));
    assert_eq!(
        key_chip(SchemeId::Falcon512).title,
        "Falcon-512 key. It is no wallet."
    );
    assert_eq!(
        compact_chip(&{
            let mut key = wallet(2, WalletClass::Hot, None);
            key.seed_kind = Some(SeedKind::Key);
            key
        }),
        "Ed25519"
    );
    // D28, D32: the signer is EPS and its key's scheme where a few words
    // name it.
    assert_eq!(
        compact_chip(&{
            let mut signer = wallet(6, WalletClass::SmartContract, Some(signer_kind(2)));
            signer.seed_kind = Some(SeedKind::Signer);
            signer
        }),
        "EPS · Ed25519"
    );
    assert_eq!(Addable::Wallet(SeedKind::Signer).label(), "EPS · Ed25519");
}

#[test]
fn a_sub_account_is_named_by_its_name_alone_and_by_its_number_only_without_one() {
    use super::number::{number_name, sub_label_of, sub_phrase, sub_title};
    // D31: its number is not shown beside a name.
    assert_eq!(sub_title(2, Some("Payroll")), "Payroll");
    assert_eq!(sub_title(2, None), "Sub-account 2");
    assert_eq!(sub_phrase(2, Some("Payroll")), "Payroll");
    assert_eq!(sub_phrase(2, None), "sub-account 2");
    assert_eq!(number_name("Treasury", 0, Some("ignored")), "Treasury");
    assert_eq!(
        number_name("Treasury", 2, Some("Payroll")),
        "Payroll of Treasury"
    );
    assert_eq!(
        number_name("Treasury", 2, None),
        "sub-account 2 of Treasury"
    );

    let mut payroll = sub(1);
    payroll.label = Some("Payroll".into());
    let treasury = seed("Treasury", vec![sub(0), payroll, sub(2)]);
    let seeds = std::slice::from_ref(&treasury);
    assert_eq!(
        sub_label_of(seeds, treasury.id, 1).as_deref(),
        Some("Payroll")
    );
    assert_eq!(sub_label_of(seeds, treasury.id, 2), None);
    assert_eq!(sub_label_of(seeds, treasury.id, 9), None);
}
