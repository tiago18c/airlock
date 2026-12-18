//! How the share dialogs read what another device sent, and which wallets
//! of an account may be made default.

use super::*;
use wallet_core::protocol::{payload_json, KeyRole};
use wallet_core::{SeedSource, SubAccount, WalletClass};

fn pk(n: u8) -> Pubkey {
    Pubkey::new_from_array([n; 32])
}

fn key(role: KeyRole, n: u8, label: &str) -> WalletKey {
    WalletKey {
        role,
        label: label.into(),
        key: pk(n).to_bytes().to_vec(),
    }
}

/// The Key and Signer of number `sub` of an account named "Treasury",
/// whose Ed25519 key is `pk(9)`.
fn shared(sub: u32) -> SeedKeys {
    SeedKeys {
        label: "Treasury".into(),
        mark: [0xa1; 16],
        sub,
        keys: vec![
            key(KeyRole::Address, 9, "Treasury · Key"),
            key(KeyRole::Programmatic, 9, "Treasury · Signer"),
        ],
    }
}

fn wallet(label: &str, address: Pubkey) -> WalletSummary {
    WalletSummary {
        id: WalletId::new(),
        label: label.into(),
        tags: Vec::new(),
        class: WalletClass::Hot,
        summary: String::new(),
        address: Some(address),
        wrong_key: false,
        contract: None,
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

fn account(label: &str, default: Option<SeedKind>) -> SeedRecord {
    let mut zero = SubAccount::from_key(0, pk(9));
    zero.default = default;
    SeedRecord {
        id: SeedId::new(),
        label: label.into(),
        mark: SeedMark([0xa1; 16]),
        secret: None,
        made_here: false,
        subs: vec![zero],
    }
}

fn of(mut wallet: WalletSummary, seed: SeedId, kind: SeedKind) -> WalletSummary {
    wallet.source = Some(SeedSource {
        seed,
        sub: 0,
        path: None,
    });
    wallet.seed_kind = Some(kind);
    wallet
}

#[test]
fn an_accounts_keys_are_read_on_their_own() {
    let seed = shared(1);
    assert_eq!(
        read_objects(vec![QrObject::SeedKeys(seed.clone())]),
        Ok(ReadKeys::Account(seed.clone()))
    );
    // Pasted as text, as the export dialog shows it.
    let text = payload_json(&[QrObject::SeedKeys(seed.clone())]).unwrap();
    let pasted = parse_payload_text(&text).unwrap();
    assert_eq!(read_objects(pasted), Ok(ReadKeys::Account(seed.clone())));

    let mixed = vec![
        QrObject::SeedKeys(seed.clone()),
        QrObject::WalletKeys(vec![key(KeyRole::Address, 3, "Other")]),
    ];
    assert!(read_objects(mixed).is_err());
    let twice = vec![QrObject::SeedKeys(seed.clone()), QrObject::SeedKeys(seed)];
    assert!(read_objects(twice).is_err());
}

#[test]
fn wallet_keys_are_read_together_and_other_objects_are_turned_away() {
    let one = key(KeyRole::Address, 3, "One");
    let two = key(KeyRole::Address, 4, "Two");
    assert_eq!(
        read_objects(vec![
            QrObject::WalletKeys(vec![one.clone()]),
            QrObject::WalletKeys(vec![two.clone()]),
        ]),
        Ok(ReadKeys::Wallets(vec![one, two]))
    );
    let other = QrObject::PublicKey {
        verifier: [1; 32],
        key: vec![2; 32],
    };
    assert!(read_objects(vec![other]).is_err());
}

#[test]
fn a_new_accounts_keys_are_listed_under_its_label_with_their_kinds() {
    let read = read_account(&shared(0), &[], &[], &[]);
    assert_eq!(read.here, None);
    let kinds: Vec<&str> = read.keys.iter().map(|row| row.kind.as_str()).collect();
    assert_eq!(kinds, ["Ed25519", "Programmatic signer"]);
    let labels: Vec<&str> = read.keys.iter().map(|row| row.label.as_str()).collect();
    assert_eq!(
        labels,
        ["Treasury · Ed25519", "Treasury · Programmatic signer"]
    );
    assert_eq!(read.keys[0].address, Some(pk(9)));
    assert_eq!(
        read.keys[1].address,
        Some(wallet_core::programmatic::programmatic_signer_address(&pk(
            9
        )))
    );
    assert!(read.keys.iter().all(|row| row.arrival == Arrival::New));

    let one = read_account(&shared(2), &[], &[], &[]);
    assert_eq!(one.keys[0].label, "Treasury 2 · Ed25519");
}

#[test]
fn an_account_already_here_is_found_by_its_mark_and_names_its_keys() {
    let here = account("Ops", None);
    let key = of(wallet("Ops · Key", pk(9)), here.id, SeedKind::Key);
    let read = read_account(&shared(0), &[key], std::slice::from_ref(&here), &[here.id]);
    assert_eq!(read.here, Some(("Ops".to_string(), true)));
    assert_eq!(read.keys[1].label, "Ops · Programmatic signer");
    assert_eq!(
        read.keys[0].arrival,
        Arrival::AlreadyHere {
            label: "Ops · Key".into()
        }
    );
    assert_eq!(read.keys[1].arrival, Arrival::New);

    let elsewhere = read_account(&shared(0), &[], std::slice::from_ref(&here), &[]);
    assert_eq!(elsewhere.here, Some(("Ops".to_string(), false)));
}

#[test]
fn a_multisig_among_an_accounts_keys_is_refused() {
    let mut seed = shared(0);
    seed.keys.push(key(
        KeyRole::Squads {
            program: 0,
            vault: 0,
        },
        5,
        "Squad",
    ));
    let read = read_account(&seed, &[], &[], &[]);
    assert!(matches!(read.keys[2].arrival, Arrival::Refused(_)));
}

#[test]
fn make_default_is_offered_for_a_wallet_that_is_not_its_keys_default() {
    let mut here = account("Treasury", None);
    let key = of(wallet("Key", pk(9)), here.id, SeedKind::Key);
    let signer = of(wallet("Signer", pk(8)), here.id, SeedKind::Signer);
    let falcon = SeedKind::Vector {
        scheme: wallet_core::vector::SchemeId::Falcon512,
    };
    let vector = of(wallet("Vector", pk(6)), here.id, falcon);
    let wallets = vec![key.clone(), signer.clone(), vector.clone()];
    let seeds = vec![here.clone()];
    assert_eq!(may_make_default(&key, &wallets, &seeds), None);
    let choice = may_make_default(&signer, &wallets, &seeds).unwrap();
    assert_eq!(
        (choice.seed, choice.sub, choice.kind),
        (here.id, 0, SeedKind::Signer)
    );
    assert!(choice
        .title
        .starts_with("Make this the default of its Ed25519 key"));
    // The Ed25519 key stands for the account, so its default is the
    // account's too.
    assert!(choice.title.contains("the default wallet of Treasury"));
    // A Vector wallet alone in its key's row has nothing to be chosen over.
    assert_eq!(may_make_default(&vector, &wallets, &seeds), None);

    here.subs[0].key_defaults = vec![SeedKind::Signer];
    here.subs[0].default = Some(falcon);
    let seeds = vec![here.clone()];
    assert_eq!(may_make_default(&signer, &wallets, &seeds), None);
    let choice = may_make_default(&key, &wallets, &seeds).unwrap();
    assert_eq!(choice.kind, SeedKind::Key);
    // The account is stood for by its Falcon-512 key: only the key's.
    assert!(!choice.title.contains("default wallet of"));

    // A key's own wallet alone in its row.
    let only_key = vec![key.clone()];
    assert_eq!(may_make_default(&key, &only_key, &seeds), None);

    // A wallet of no account has no default to be.
    assert_eq!(
        may_make_default(&wallet("Hot", pk(7)), &wallets, &seeds),
        None
    );
}

#[test]
fn a_key_with_no_wallet_is_listed_by_its_hash_and_takes_no_label() {
    let falcon = wallet_core::vector::SchemeId::Falcon512;
    let mut keys = shared(0);
    keys.keys.push(WalletKey {
        role: KeyRole::Key {
            verifier: falcon.verifier().to_bytes(),
        },
        label: "Falcon-512 key".into(),
        key: vec![5; falcon.key_len()],
    });
    let read = read_account(&keys, &[], &[], &[]);
    let row = &read.keys[2];
    assert_eq!(row.kind, "Falcon-512 key");
    assert!(row.lone);
    assert_eq!(row.address, None);
    assert_eq!(row.hash, Some(falcon.show_key(&keys.keys[2].key)));
    assert_eq!(
        row.note,
        "A key of the account, with no wallet. Nothing is made on chain."
    );
    assert_eq!(row.arrival, Arrival::New);

    // Kept here already by the account of the same mark.
    let mut here = account("Ops", None);
    here.subs[0].keep_key(falcon, keys.keys[2].key.clone());
    let read = read_account(&keys, &[], &[here], &[]);
    assert_eq!(
        read.keys[2].arrival,
        Arrival::AlreadyHere {
            label: "a key of Ops".into()
        }
    );
}

#[test]
fn an_ml_dsa_44_key_that_arrives_is_listed_by_its_address_never_its_hash() {
    let scheme = wallet_core::vector::SchemeId::MlDsa44;
    let mut keys = shared(0);
    keys.keys.push(WalletKey {
        role: KeyRole::Key {
            verifier: scheme.verifier().to_bytes(),
        },
        label: "ML-DSA-44 key".into(),
        key: vec![5; scheme.key_len()],
    });
    let (address, _) = wallet_core::typed_signer_address(scheme, &keys.keys[2].key).unwrap();

    // A device without the account's recovery phrase: the key, by the
    // address it signs for itself, whose wallet comes with its key elsewhere.
    let read = read_account(&keys, &[], &[], &[]);
    let row = &read.keys[2];
    assert_eq!(row.kind, "ML-DSA-44 key");
    assert!(row.lone);
    assert_eq!(row.address, Some(address));
    assert_eq!(row.hash, None);
    assert_eq!(
        row.note,
        "A key of the account, at the address it signs for itself. Its wallet is added here with its key on the other device, which signs what this one builds for it. Nothing is made on chain."
    );

    // A device that holds it makes the wallet.
    let here = account("Ops", None);
    let held = [here.id];
    let read = read_account(&keys, &[], std::slice::from_ref(&here), &held);
    assert_eq!(read.keys[2].address, Some(address));
    assert_eq!(read.keys[2].hash, None);
    assert_eq!(
        read.keys[2].note,
        "A key of the account, at the address it signs for itself. Its wallet is made here from the recovery phrase. Nothing is made on chain."
    );

    // A key with no address says what it said.
    assert_eq!(
        lone_key_note(false, true),
        "A key of the account, with no wallet. Nothing is made on chain."
    );
    assert_eq!(lone_key_note(false, false), lone_key_note(false, true));
}
