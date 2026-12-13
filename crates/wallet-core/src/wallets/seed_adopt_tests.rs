//! Tests of grouping a format 3 vault's wallets into accounts.

use super::*;
use crate::keys::signer::WalletSigner;
use crate::wallets::vector::PROGRAM_ID;
use solana_pubkey::Pubkey;

const ABANDON: &str =
    "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
const ZOO: &str = "zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo wrong";

fn key_at(phrase: &str, pass: &str, path: &str) -> Pubkey {
    let seed = Bip39Seed::from_phrase(phrase, pass).unwrap();
    seed.ed25519_at(path).unwrap().1
}

/// A seed wallet as a format 3 vault holds it, with its own address.
fn seed_wallet(label: &str, phrase: &str, pass: Option<&str>, path: &str) -> WalletRecord {
    let at = if path.is_empty() { FIRST_PATH } else { path };
    WalletRecord::from_seed_phrase(
        label,
        phrase,
        pass.map(str::to_string),
        path,
        key_at(phrase, pass.unwrap_or(""), at),
    )
}

fn upgraded(wallets: Vec<WalletRecord>) -> VaultData {
    let mut data = VaultData {
        wallets,
        selected: None,
        seeds: Vec::new(),
    };
    adopt_seeds(&mut data);
    data
}

fn record(data: &VaultData, id: WalletId) -> &WalletRecord {
    data.wallets.iter().find(|wallet| wallet.id == id).unwrap()
}

fn source(data: &VaultData, id: WalletId) -> Option<(SeedId, u32, Option<String>)> {
    record(data, id)
        .source
        .clone()
        .map(|source| (source.seed, source.sub, source.path))
}

fn account(data: &VaultData, id: SeedId) -> &SeedRecord {
    data.seeds.iter().find(|seed| seed.id == id).unwrap()
}

fn subs(account: &SeedRecord) -> Vec<u32> {
    account.subs.iter().map(|sub| sub.index).collect()
}

/// Set a Vector wallet of `scheme` made from `phrase` at key `index`, as a
/// wallet that rotated holds it.
fn at_key(wallet: &mut WalletRecord, phrase: &str, scheme: SchemeId, index: u32) {
    let seed = Bip39Seed::from_phrase(phrase, "").unwrap();
    let (_, now) = tree_key(&seed, scheme, 0, index).unwrap();
    let WalletKind::Programmatic {
        protocol: Protocol::Vector {
            phrase: Some(kept), ..
        },
        authority: Authority::Held { secret, next_leaf },
        ..
    } = &mut wallet.kind
    else {
        panic!("a Vector wallet made from a phrase");
    };
    kept.index = index;
    *secret = SecretBytes(now.to_vec());
    *next_leaf = 3;
}

fn held_secret(wallet: &WalletRecord) -> Vec<u8> {
    match &wallet.kind {
        WalletKind::Programmatic {
            authority: Authority::Held { secret, .. },
            ..
        } => secret.0.clone(),
        _ => panic!("a held key"),
    }
}

#[test]
fn two_phrases_and_a_passphrase_make_three_accounts_with_every_address_kept() {
    let path = FIRST_PATH;
    let wallets = vec![
        seed_wallet("A", ABANDON, None, path),
        seed_wallet("A, second", ABANDON, Some("pass"), path),
        seed_wallet("Z", ZOO, None, path),
        seed_wallet("A 1", ABANDON, None, "m/44'/501'/1'/0'"),
    ];
    let ids: Vec<WalletId> = wallets.iter().map(|wallet| wallet.id).collect();
    let addresses: Vec<Option<Pubkey>> = wallets.iter().map(WalletRecord::address).collect();
    let data = upgraded(wallets);

    let labels: Vec<&str> = data.seeds.iter().map(|seed| seed.label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "Recovery phrase 1",
            "Recovery phrase 2",
            "Recovery phrase 3"
        ]
    );
    let made: Vec<Bip39Seed> = [(ABANDON, ""), (ABANDON, "pass"), (ZOO, "")]
        .into_iter()
        .map(|(phrase, pass)| Bip39Seed::from_phrase(phrase, pass).unwrap())
        .collect();
    for (account, seed) in data.seeds.iter().zip(&made) {
        assert!(!account.made_here);
        assert_eq!(account.mark, SeedMark(seed.mark()));
        assert_eq!(
            account.secret.as_ref().map(|secret| secret.0.as_slice()),
            Some(seed.as_bytes().as_slice())
        );
    }
    for (id, address) in ids.iter().zip(&addresses) {
        let wallet = record(&data, *id);
        assert!(matches!(wallet.kind, WalletKind::Keypair { .. }));
        assert_eq!(wallet.address(), *address);
        assert_eq!(wallet.signer().unwrap().pubkey(), address.unwrap());
        assert_eq!(wallet.seed_kind(), Some(SeedKind::Key));
    }
    let [a, a_pass, z] = [0, 1, 2].map(|at| data.seeds[at].id);
    assert_eq!(source(&data, ids[0]), Some((a, 0, None)));
    assert_eq!(source(&data, ids[1]), Some((a_pass, 0, None)));
    assert_eq!(source(&data, ids[2]), Some((z, 0, None)));
    assert_eq!(source(&data, ids[3]), Some((a, 1, None)));
    assert_eq!(subs(account(&data, a)), [0, 1]);
    for open in &account(&data, a).subs {
        assert_eq!(open.opened, [SeedKind::Key]);
    }
    assert_eq!(account(&data, a).subs[1].ed25519, addresses[3].unwrap());

    let text = serde_json::to_string(&data).unwrap();
    for gone in [
        "abandon",
        "about",
        "zoo zoo",
        "wrong",
        "mnemonic",
        "passphrase",
        "\"pass\"",
    ] {
        assert!(!text.contains(gone), "{gone} is left in {text}");
    }
}

#[test]
fn a_custom_path_keeps_it_and_the_plain_one_is_its_number() {
    let three = seed_wallet("Three", ABANDON, None, "m/44'/501'/3'/0'");
    let five = seed_wallet("Five", ABANDON, None, "m/44'/501'/5'");
    let ids = [three.id, five.id];
    let data = upgraded(vec![three, five]);

    assert_eq!(data.seeds.len(), 1);
    let id = data.seeds[0].id;
    assert_eq!(source(&data, ids[0]), Some((id, 3, None)));
    assert_eq!(
        source(&data, ids[1]),
        Some((id, 5, Some("m/44'/501'/5'".into())))
    );
    // Number 0 is always there, with nothing taken into it.
    let account = account(&data, id);
    assert_eq!(subs(account), [0, 3, 5]);
    assert!(account.subs[0].opened.is_empty());
    // The wallet at a path of its own is of number 5 and is not its Key.
    assert_eq!(record(&data, ids[0]).seed_kind(), Some(SeedKind::Key));
    assert_eq!(record(&data, ids[1]).seed_kind(), None);
    assert!(account.sub(5).unwrap().opened.is_empty());
    assert_eq!(data.seed_wallet(id, 5, SeedKind::Key), None);
    assert_eq!(
        data.summary_of(record(&data, ids[1])),
        "Recovery phrase 1 5 · m/44'/501'/5'"
    );
}

#[test]
fn the_key_of_a_number_is_added_beside_a_wallet_at_a_path_of_its_own() {
    let short = seed_wallet("Short", ABANDON, None, "m/44'/501'/1'");
    let short_id = short.id;
    let mut data = upgraded(vec![short]);
    let id = data.seeds[0].id;

    let added = data.open_kind(id, 1, SeedKind::Signer, "Signer").unwrap();
    assert_eq!(added.len(), 2, "the Key, then its signer");
    let key = record(&data, added[0]);
    assert_ne!(key.id, short_id);
    assert_eq!(key.address(), Some(key_at(ABANDON, "", "m/44'/501'/1'/0'")));
    assert_eq!(data.seed_wallet(id, 1, SeedKind::Key), Some(added[0]));
    // The signer is of the Key's address, and names the Key as who signs.
    let open = data.seeds[0].sub(1).unwrap();
    assert_eq!(key.address(), Some(open.ed25519));
    assert_eq!(
        source(&data, short_id),
        Some((id, 1, Some("m/44'/501'/1'".into())))
    );
}

#[test]
fn a_record_whose_check_fails_is_left_exactly_as_it_was() {
    let wrong = WalletRecord::from_seed_phrase(
        "Wrong address",
        ABANDON,
        None,
        FIRST_PATH,
        Pubkey::new_unique(),
    );
    // A path outside the presets, whose address its words do not give.
    let deep = WalletRecord::from_seed_phrase(
        "Deep",
        ZOO,
        None,
        "m/44'/501'/0'/0'/1'",
        Pubkey::new_unique(),
    );
    let bad_words = WalletRecord::from_seed_phrase(
        "Not a phrase",
        "zoo zoo",
        None,
        FIRST_PATH,
        Pubkey::new_unique(),
    );
    let before = vec![wrong, deep, bad_words];
    let data = upgraded(before.clone());
    assert_eq!(data.wallets, before);
    assert!(
        data.seeds.is_empty(),
        "a phrase none passes makes no account"
    );
}

#[test]
fn of_two_wallets_of_the_same_key_the_first_takes_it() {
    let first = seed_wallet("First", ABANDON, None, FIRST_PATH);
    // No path: the first account's, the same key.
    let again = seed_wallet("Again", ABANDON, None, "");
    // Another key, at the same number.
    let short = seed_wallet("Short", ABANDON, None, "m/44'/501'/0'");
    let again_before = again.clone();
    let (first_id, short_id) = (first.id, short.id);
    let data = upgraded(vec![first, again, short]);
    let id = data.seeds[0].id;
    assert_eq!(source(&data, first_id), Some((id, 0, None)));
    assert_eq!(data.wallets[1], again_before);
    // A key at a path of its own takes nobody's place.
    assert_eq!(
        source(&data, short_id),
        Some((id, 0, Some("m/44'/501'/0'".into())))
    );
    assert_eq!(data.seeds[0].subs[0].opened, [SeedKind::Key]);
}

#[test]
fn a_vector_wallet_of_a_phrase_joins_its_account_at_the_key_it_is_at() {
    let key = seed_wallet("Key", ABANDON, None, FIRST_PATH);
    let mut xmss =
        WalletRecord::vector_from_phrase("Quantum", SchemeId::Xmss, PROGRAM_ID, ABANDON, false)
            .unwrap();
    at_key(&mut xmss, ABANDON, SchemeId::Xmss, 2);
    let first_key = xmss.kind.vector_settings().unwrap().key.to_vec();
    let held = held_secret(&xmss);
    // What the words would have made next.
    let mut by_words = xmss.clone();
    by_words.prepare_vector_next_key(&[]).unwrap();
    let ml_dsa =
        WalletRecord::vector_from_phrase("Lattice", SchemeId::MlDsa44, PROGRAM_ID, ZOO, false)
            .unwrap();
    let addresses = [xmss.address(), ml_dsa.address()];
    let ids = [key.id, xmss.id, ml_dsa.id];
    let mut data = upgraded(vec![key, xmss, ml_dsa]);

    let [a, z] = [0, 1].map(|at| data.seeds[at].id);
    assert_eq!(source(&data, ids[0]), Some((a, 0, None)));
    assert_eq!(source(&data, ids[1]), Some((a, 0, None)));
    assert_eq!(source(&data, ids[2]), Some((z, 0, None)));
    let xmss = record(&data, ids[1]);
    assert_eq!(xmss.address(), addresses[0]);
    assert_eq!(held_secret(xmss), held);
    assert_eq!(
        xmss.kind.vector_settings().unwrap().key,
        first_key.as_slice()
    );
    let phrase = xmss.vector_phrase().unwrap();
    assert!(phrase.words.0.is_empty());
    assert_eq!((phrase.index, phrase.restored), (2, false));
    let ml_dsa = record(&data, ids[2]);
    assert_eq!(ml_dsa.address(), addresses[1]);
    assert!(ml_dsa.vector_phrase().is_none());

    let xmss_kind = SeedKind::Vector {
        scheme: SchemeId::Xmss,
    };
    let open = &account(&data, a).subs[0];
    assert_eq!(open.opened, [SeedKind::Key, xmss_kind]);
    assert_eq!(open.key(SchemeId::Xmss), Some(first_key.as_slice()));
    let open = &account(&data, z).subs[0];
    assert_eq!(
        open.opened,
        [SeedKind::Vector {
            scheme: SchemeId::MlDsa44
        }]
    );
    let text = serde_json::to_string(&data).unwrap();
    assert!(
        !text.contains("abandon") && !text.contains("zoo zoo"),
        "{text}"
    );

    // Key 3 now comes from the account's seed, and is what the words made.
    data.prepare_vector_next_key(ids[1]).unwrap();
    let next = |wallet: &WalletRecord| match &wallet.kind {
        WalletKind::Programmatic {
            protocol: Protocol::Vector { next_pubkey, .. },
            ..
        } => next_pubkey.clone(),
        _ => None,
    };
    assert!(next(&by_words).is_some());
    assert_eq!(next(record(&data, ids[1])), next(&by_words));
}

#[test]
fn a_vector_wallet_whose_key_is_not_its_words_at_its_number_is_left_alone() {
    let mut xmss =
        WalletRecord::vector_from_phrase("Quantum", SchemeId::Xmss, PROGRAM_ID, ZOO, false)
            .unwrap();
    // It says key 1, and holds key 0.
    if let WalletKind::Programmatic {
        protocol: Protocol::Vector {
            phrase: Some(kept), ..
        },
        ..
    } = &mut xmss.kind
    {
        kept.index = 1;
    }
    let before = vec![xmss];
    let data = upgraded(before.clone());
    assert_eq!(data.wallets, before);
    assert!(data.seeds.is_empty());
}

#[test]
fn the_signer_and_vector_wallet_of_a_key_taken_in_go_with_it() {
    let key = seed_wallet("Key", ABANDON, None, "m/44'/501'/2'/0'");
    let pubkey = key.address().unwrap();
    let signer = WalletRecord::programmatic("Signer", pubkey, Some(key.id));
    let vector = WalletRecord::vector(
        "Vector",
        SchemeId::Ed25519,
        PROGRAM_ID,
        pubkey.to_bytes().to_vec(),
        Authority::Wallet { wallet: key.id },
    );
    let twice = WalletRecord::programmatic("Signer again", pubkey, Some(key.id));
    let stray = WalletRecord::programmatic("Stray", Pubkey::new_unique(), Some(key.id));
    // A key at a custom path: its signer is not the one its number's Key has.
    let custom = seed_wallet("Custom", ABANDON, None, "m/44'/501'/4'");
    let custom_signer =
        WalletRecord::programmatic("Custom signer", custom.address().unwrap(), Some(custom.id));
    let left = [twice.clone(), stray.clone(), custom_signer.clone()];
    let ids = [key.id, signer.id, vector.id, custom.id];
    let data = upgraded(vec![
        signer,
        key,
        vector,
        twice,
        stray,
        custom,
        custom_signer,
    ]);

    let a = data.seeds[0].id;
    assert_eq!(source(&data, ids[0]), Some((a, 2, None)));
    assert_eq!(source(&data, ids[1]), Some((a, 2, None)));
    assert_eq!(source(&data, ids[2]), Some((a, 2, None)));
    assert_eq!(
        source(&data, ids[3]),
        Some((a, 4, Some("m/44'/501'/4'".into())))
    );
    for wallet in left {
        assert_eq!(record(&data, wallet.id), &wallet);
    }
    let open = account(&data, a).sub(2).unwrap();
    assert_eq!(
        open.opened,
        [
            SeedKind::Key,
            SeedKind::Signer,
            SeedKind::Vector {
                scheme: SchemeId::Ed25519
            }
        ]
    );
    assert!(account(&data, a).sub(4).unwrap().opened.is_empty());
}

#[test]
fn a_wallet_at_a_path_outside_the_presets_is_of_its_account_and_of_no_number() {
    let key = seed_wallet("Key", ABANDON, None, FIRST_PATH);
    let deep = seed_wallet("Deep", ABANDON, None, "m/44'/501'/0'/0'/3'");
    // No 44'/501' at all.
    let bare = seed_wallet("Bare", ABANDON, None, "m/0'/7'");
    let zoo = seed_wallet("Zoo", ZOO, None, "m/1'/2'");
    let ids = [key.id, deep.id, bare.id, zoo.id];
    let addresses: Vec<Option<Pubkey>> = [&key, &deep, &bare, &zoo]
        .into_iter()
        .map(WalletRecord::address)
        .collect();
    let data = upgraded(vec![key, deep, bare, zoo]);

    // Two phrases, two accounts, each with number 0 only.
    assert_eq!(data.seeds.len(), 2);
    let (a, z) = (data.seeds[0].id, data.seeds[1].id);
    assert_eq!(subs(account(&data, a)), [0]);
    assert_eq!(subs(account(&data, z)), [0]);
    // The Key of number 0 is grouped as before.
    assert_eq!(source(&data, ids[0]), Some((a, 0, None)));
    assert_eq!(data.seed_wallet(a, 0, SeedKind::Key), Some(ids[0]));
    assert_eq!(account(&data, a).subs[0].opened, [SeedKind::Key]);
    for (id, at, path) in [
        (ids[1], a, "m/44'/501'/0'/0'/3'"),
        (ids[2], a, "m/0'/7'"),
        (ids[3], z, "m/1'/2'"),
    ] {
        let wallet = record(&data, id);
        let kept = wallet.source.clone().unwrap();
        assert_eq!(kept, SeedSource::other_path(at, path.into()));
        assert_eq!(kept.number(), None);
        assert_eq!(wallet.seed_kind(), None);
        assert!(matches!(wallet.kind, WalletKind::Keypair { .. }));
        let phrase = if at == a { ABANDON } else { ZOO };
        assert_eq!(
            wallet.signer().unwrap().pubkey(),
            key_at(phrase, "", path),
            "it signs with the key at its path"
        );
        let text = serde_json::to_string(wallet).unwrap();
        assert!(!text.contains("abandon") && !text.contains("zoo"));
    }
    // Ids and addresses do not change.
    let after: Vec<Option<Pubkey>> = ids.iter().map(|id| record(&data, *id).address()).collect();
    assert_eq!(after, addresses);
    assert_eq!(
        data.summary_of(record(&data, ids[1])),
        "Recovery phrase 1 · m/44'/501'/0'/0'/3'"
    );
}

#[test]
fn a_wallet_at_a_path_outside_the_presets_alone_makes_its_account() {
    let deep = seed_wallet("Deep", ABANDON, Some("pass"), "m/44'/501'/0'/0'/3'");
    let id = deep.id;
    let data = upgraded(vec![deep]);
    assert_eq!(data.seeds.len(), 1);
    let made = Bip39Seed::from_phrase(ABANDON, "pass").unwrap();
    assert_eq!(data.seeds[0].mark, SeedMark(made.mark()));
    assert_eq!(subs(&data.seeds[0]), [0]);
    assert!(data.seeds[0].subs[0].opened.is_empty());
    assert_eq!(
        record(&data, id).source,
        Some(SeedSource::other_path(
            data.seeds[0].id,
            "m/44'/501'/0'/0'/3'".into()
        ))
    );
    assert_eq!(data.seed_wallet(data.seeds[0].id, 0, SeedKind::Key), None);
}
