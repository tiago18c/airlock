use super::*;
use crate::error::SignError;
use crate::keys::signer::{KeypairSigner, WalletSigner};
use crate::transport::protocol::{decode_object, encode_object, encode_wallet_keys, QrObject};
use crate::wallets::vector::new_held_key;
use wallet_vault::SecretBytes;

/// The device that holds the keys: a hot wallet, and a Vector wallet of
/// each offered scheme with its key kept in the record.
fn airgap() -> (VaultData, Pubkey) {
    let mut data = VaultData::default();
    let key = KeypairSigner::new_random();
    let hot = WalletRecord::from_keypair_seed("Cold", key.seed_bytes());
    data.wallets.push(hot);
    for scheme in [SchemeId::MlDsa44, SchemeId::Falcon512, SchemeId::Xmss] {
        let (public, secret) = new_held_key(scheme);
        data.wallets.push(WalletRecord::vector(
            scheme.label(),
            scheme,
            PROGRAM_ID,
            public,
            Authority::Held {
                secret: SecretBytes(secret),
                next_leaf: 0,
            },
        ));
    }
    (data, key.pubkey())
}

fn to_add(keys: &[WalletKey]) -> Vec<KeyToAdd> {
    keys.iter()
        .map(|key| KeyToAdd {
            key: key.clone(),
            label: key.label.clone(),
        })
        .collect()
}

#[test]
fn every_key_and_vector_wallet_is_exported_and_lands_at_the_same_address() {
    let (airgap, cold) = airgap();
    let summaries = airgap.summaries();
    let exported = exportable(&summaries);
    assert_eq!(exported.len(), 4);
    assert_eq!(exported[0].key.role, KeyRole::Address);
    assert_eq!(exported[0].key.key, cold.to_bytes().to_vec());

    // Across a QR transfer, as one object or several.
    let keys: Vec<WalletKey> = exported.iter().map(|one| one.key.clone()).collect();
    let mut carried = Vec::new();
    for object in encode_wallet_keys(&keys).unwrap() {
        let payload = encode_object(&object).unwrap();
        let QrObject::WalletKeys(part) = decode_object(&payload).unwrap() else {
            panic!("wallet keys");
        };
        carried.extend(part);
    }
    assert_eq!(carried, keys);

    let mut online = VaultData::default();
    let seen = arriving(&online.summaries(), &carried);
    assert!(seen.iter().all(|key| key.arrival == Arrival::New));
    let added = online.add_wallet_keys(&to_add(&carried), None).unwrap();
    assert_eq!(added.len(), 4);
    for (here, there) in online.summaries().iter().zip(&summaries) {
        assert_eq!(here.address, there.address, "{}", there.label);
        assert_eq!(here.label, there.label);
    }
    assert_eq!(online.wallets[0].kind.class(), WalletClass::Offline);
    for wallet in &online.wallets[1..] {
        let settings = wallet.kind.vector_settings().unwrap();
        assert_eq!(*settings.authority, Authority::Outside);
    }

    // Read again, nothing is new.
    let again = arriving(&online.summaries(), &carried);
    assert!(again
        .iter()
        .all(|key| matches!(key.arrival, Arrival::AlreadyHere { .. })));
    assert!(online.add_wallet_keys(&to_add(&carried), None).is_err());
}

#[test]
fn a_seed_vault_wallet_exports_its_address_as_an_offline_wallet() {
    let address = KeypairSigner::new_random().pubkey();
    let mut phone = VaultData::default();
    phone.wallets.push(WalletRecord::hardware(
        "Saga",
        crate::HardwareVendor::SeedVault,
        address,
        "m/44'/501'/0'/0'",
    ));
    let exported = exportable(&phone.summaries());
    assert_eq!(exported.len(), 1);
    assert_eq!(exported[0].key.role, KeyRole::Address);
    assert_eq!(exported[0].becomes, "Offline wallet");

    let mut online = VaultData::default();
    let added = online
        .add_wallet_keys(&to_add(&[exported[0].key.clone()]), None)
        .unwrap();
    assert_eq!(added[0].address, address);
    assert!(added[0].offline);
}

#[test]
fn one_wallet_exports_on_its_own() {
    let (airgap, _) = airgap();
    let exported = exportable(&airgap.summaries());
    let one = &exported[1];
    let objects = encode_wallet_keys(std::slice::from_ref(&one.key)).unwrap();
    assert_eq!(objects.len(), 1);
    let mut online = VaultData::default();
    let QrObject::WalletKeys(keys) = decode_object(&encode_object(&objects[0]).unwrap()).unwrap()
    else {
        panic!("wallet keys");
    };
    let added = online.add_wallet_keys(&to_add(&keys), None).unwrap();
    assert_eq!(added.len(), 1);
    assert!(!added[0].offline);
    assert_eq!(Some(added[0].address), airgap.wallets[1].address());
}

#[test]
fn an_ed25519_vector_account_signs_as_the_offline_wallet_added_with_it() {
    let key = KeypairSigner::new_random();
    let keys = vec![
        WalletKey {
            role: KeyRole::Vector {
                verifier: SchemeId::Ed25519.verifier().to_bytes(),
            },
            label: "Vector".into(),
            key: key.pubkey().to_bytes().to_vec(),
        },
        WalletKey {
            role: KeyRole::Address,
            label: "Cold".into(),
            key: key.pubkey().to_bytes().to_vec(),
        },
    ];
    let mut online = VaultData::default();
    let added = online.add_wallet_keys(&to_add(&keys), None).unwrap();
    // The address goes in first, whatever the order it came in.
    assert!(added[0].offline);
    let vector = online
        .wallets
        .iter()
        .find_map(|wallet| wallet.kind.vector_settings())
        .unwrap();
    assert_eq!(
        *vector.authority,
        Authority::Wallet {
            wallet: added[0].id
        }
    );
}

#[test]
fn a_key_of_the_wrong_length_is_refused_and_one_listed_twice_is_new_once() {
    let short = WalletKey {
        role: KeyRole::Vector {
            verifier: SchemeId::MlDsa44.verifier().to_bytes(),
        },
        label: "Short".into(),
        key: vec![1; 100],
    };
    let cold = WalletKey {
        role: KeyRole::Address,
        label: "Cold".into(),
        key: vec![7; 32],
    };
    let seen = arriving(&[], &[short, cold.clone(), cold]);
    assert!(matches!(seen[0].arrival, Arrival::Refused(_)));
    assert_eq!(seen[0].address, None);
    assert_eq!(seen[1].arrival, Arrival::New);
    assert_eq!(
        seen[2].arrival,
        Arrival::AlreadyHere {
            label: "Cold".into()
        }
    );
}

#[test]
fn a_vector_key_of_a_verifier_this_build_does_not_know_is_refused() {
    let unknown = WalletKey {
        role: KeyRole::Vector { verifier: [9; 32] },
        label: "Unknown".into(),
        key: vec![1; 32],
    };
    let seen = arriving(&[], &[unknown]);
    assert!(
        matches!(&seen[0].arrival, Arrival::Refused(why) if why.contains("verifier program")),
        "{:?}",
        seen[0].arrival
    );
    assert_eq!(seen[0].address, None);
}

#[test]
fn a_key_needs_a_label() {
    let mut online = VaultData::default();
    let refused = online.add_wallet_keys(
        &[KeyToAdd {
            key: WalletKey {
                role: KeyRole::Address,
                label: String::new(),
                key: vec![7; 32],
            },
            label: "  ".into(),
        }],
        None,
    );
    assert_eq!(refused, Err(RosterError::NoLabel));
}

#[test]
fn programmatic_signers_and_multisigs_are_exported_and_land_as_themselves() {
    let mut airgap = VaultData::default();
    let key = KeypairSigner::new_random();
    let hot = WalletRecord::from_keypair_seed("Cold", key.seed_bytes());
    let hot_id = hot.id;
    airgap.wallets.push(hot);
    airgap.wallets.push(WalletRecord::programmatic(
        "Signer",
        key.pubkey(),
        Some(hot_id),
    ));
    let squad = Squad::v4(&KeypairSigner::new_random().pubkey());
    let members = vec![key.pubkey(), KeypairSigner::new_random().pubkey()];
    airgap
        .wallets
        .push(WalletRecord::squads("Treasury", squad, members.clone(), 2));
    let mut second = WalletRecord::squads("Payroll", squad, members, 2);
    if let WalletKind::Squads { vault, .. } = &mut second.kind {
        *vault = squad.vault(3);
    }
    airgap.wallets.push(second);

    let summaries = airgap.summaries();
    let exported = exportable(&summaries);
    let roles: Vec<KeyRole> = exported.iter().map(|one| one.key.role).collect();
    assert_eq!(
        roles,
        [
            KeyRole::Address,
            KeyRole::Programmatic,
            KeyRole::Squads {
                program: 0,
                vault: 0
            },
            KeyRole::Squads {
                program: 0,
                vault: 3
            },
        ]
    );
    assert_eq!(exported[1].key.key, key.pubkey().to_bytes().to_vec());
    assert_eq!(exported[2].key.key, squad.address.to_bytes().to_vec());

    let keys: Vec<WalletKey> = exported.iter().map(|one| one.key.clone()).collect();
    let mut online = VaultData::default();
    let seen = arriving(&online.summaries(), &keys);
    assert!(seen.iter().all(|key| key.arrival == Arrival::New));
    assert_eq!(seen[3].becomes, "Squads v4 · vault 3");
    online.add_wallet_keys(&to_add(&keys), None).unwrap();
    for (here, there) in online.summaries().iter().zip(&summaries) {
        assert_eq!(here.address, there.address, "{}", there.label);
        assert_eq!(here.label, there.label);
    }

    // The signer acts through the offline wallet of its authority, added
    // with it.
    let cold = online.wallets[0].id;
    assert_eq!(online.wallets[0].kind.class(), WalletClass::Offline);
    assert!(matches!(
        &online.wallets[1].kind,
        WalletKind::Programmatic {
            authority: Authority::Wallet { wallet },
            ..
        } if *wallet == cold
    ));
    // A multisig arrives without its members, which the chain has.
    let WalletKind::Squads {
        multisig, members, ..
    } = &online.wallets[2].kind
    else {
        panic!("a multisig");
    };
    assert_eq!(*multisig, squad.address);
    assert!(members.is_empty());
}

#[test]
fn a_programmatic_signer_alone_has_its_key_elsewhere() {
    let authority = KeypairSigner::new_random().pubkey();
    let key = WalletKey {
        role: KeyRole::Programmatic,
        label: "Signer".into(),
        key: authority.to_bytes().to_vec(),
    };
    let mut online = VaultData::default();
    online.add_wallet_keys(&to_add(&[key]), None).unwrap();
    assert_eq!(
        online.summaries()[0].address,
        Some(programmatic_signer_address(&authority))
    );
    assert!(matches!(
        online.wallets[0].kind,
        WalletKind::Programmatic {
            authority: Authority::Outside,
            ..
        }
    ));
}

#[test]
fn a_multisig_of_an_unknown_program_is_refused() {
    let key = WalletKey {
        role: KeyRole::Squads {
            program: 9,
            vault: 0,
        },
        label: "Treasury".into(),
        key: vec![7; 32],
    };
    let seen = arriving(&[], std::slice::from_ref(&key));
    assert!(matches!(seen[0].arrival, Arrival::Refused(_)));
    let mut online = VaultData::default();
    assert!(online.add_wallet_keys(&to_add(&[key]), None).is_err());
}

mod accounts {
    use super::*;
    use crate::keys::derive::Bip39Seed;
    use crate::transport::protocol::encode_seed_keys;

    const PHRASE: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon art";

    const ML_DSA: SeedKind = SeedKind::Vector {
        scheme: SchemeId::MlDsa44,
    };

    const TYPED: SeedKind = SeedKind::TypedSigner {
        scheme: SchemeId::MlDsa44,
    };

    fn seed() -> Bip39Seed {
        Bip39Seed::from_phrase(PHRASE, "").unwrap()
    }

    /// Device A: the account Treasury, holding its seed, with its Key, its
    /// Signer and an ML-DSA-44 Vector wallet at number 0, and a Key at 1.
    fn device_a() -> (VaultData, SeedId) {
        let mut data = VaultData::default();
        let seed = data.add_seed("Treasury", &seed(), true).unwrap();
        data.open_kind(seed, 0, SeedKind::Key, "Treasury · Key")
            .unwrap();
        data.open_kind(seed, 0, SeedKind::Signer, "Treasury · Signer")
            .unwrap();
        data.open_kind(seed, 0, ML_DSA, "Treasury · ML-DSA-44")
            .unwrap();
        data.open_kind(seed, 1, SeedKind::Key, "Payroll · Key")
            .unwrap();
        (data, seed)
    }

    /// What A shows for number `sub`, carried across a QR transfer.
    fn carried(a: &VaultData, seed: SeedId, sub: u32) -> SeedKeys {
        let keys = exportable_sub(a, seed, sub).unwrap();
        let payload = encode_seed_keys(&keys).unwrap();
        let QrObject::SeedKeys(back) = decode_object(&payload).unwrap() else {
            panic!("seed keys");
        };
        assert_eq!(back, keys);
        back
    }

    fn labels(keys: &SeedKeys) -> Vec<String> {
        keys.keys.iter().map(|key| key.label.clone()).collect()
    }

    fn add(data: &mut VaultData, keys: &SeedKeys) -> Result<Vec<WalletId>, RosterError> {
        data.add_seed_keys(keys, &labels(keys), None)
    }

    fn wallet(data: &VaultData, id: WalletId) -> &WalletRecord {
        data.wallets.iter().find(|wallet| wallet.id == id).unwrap()
    }

    fn snapshot(data: &VaultData) -> serde_json::Value {
        serde_json::to_value(data).unwrap()
    }

    #[test]
    fn an_account_crosses_to_another_device_without_its_seed() {
        let (a, seed) = device_a();
        let keys = carried(&a, seed, 0);
        assert_eq!(keys.label, "Treasury");
        assert_eq!(keys.mark, a.seeds[0].mark.0);
        assert_eq!(keys.sub, 0);
        let roles: Vec<KeyRole> = keys.keys.iter().map(|key| key.role).collect();
        assert_eq!(
            roles,
            [
                KeyRole::Address,
                KeyRole::Programmatic,
                KeyRole::Vector {
                    verifier: SchemeId::MlDsa44.verifier().to_bytes()
                },
            ]
        );

        let mut b = VaultData::default();
        let added = add(&mut b, &keys).unwrap();
        assert_eq!(added.len(), 3);
        assert_eq!(b.seeds.len(), 1);
        let account = &b.seeds[0];
        assert_eq!(account.label, "Treasury");
        assert_eq!(account.mark, a.seeds[0].mark);
        assert_eq!(account.secret, None);
        assert!(!account.made_here);
        let open = account.sub(0).unwrap();
        assert_eq!(open.ed25519, a.seeds[0].subs[0].ed25519);
        // The ML-DSA-44 key's own wallet comes too, with its key elsewhere.
        assert_eq!(
            open.opened,
            [SeedKind::Key, SeedKind::Signer, ML_DSA, TYPED]
        );
        assert_eq!(open.key(SchemeId::MlDsa44), Some(&keys.keys[2].key[..]));

        for (id, kind) in added.iter().zip([SeedKind::Key, SeedKind::Signer, ML_DSA]) {
            let here = wallet(&b, *id);
            let there = wallet(&a, a.seed_wallet(seed, 0, kind).unwrap());
            assert_eq!(here.address(), there.address(), "{}", there.label);
            assert_eq!(here.label, there.label);
            assert_eq!(here.seed_kind(), Some(kind));
            assert_eq!(
                here.source,
                Some(SeedSource {
                    seed: account.id,
                    sub: 0,
                    path: None
                })
            );
        }
        // The Key is an offline wallet, and what it controls signs as it.
        let key = added[0];
        assert_eq!(wallet(&b, key).kind.class(), WalletClass::Offline);
        assert!(matches!(
            &wallet(&b, added[1]).kind,
            WalletKind::Programmatic {
                authority: Authority::Wallet { wallet },
                ..
            } if *wallet == key
        ));
        let vector = wallet(&b, added[2]).kind.vector_settings().unwrap();
        assert_eq!(*vector.authority, Authority::Outside);

        // Number 1 joins the same account.
        let payroll = carried(&a, seed, 1);
        let added = add(&mut b, &payroll).unwrap();
        assert_eq!(b.seeds.len(), 1);
        let indexes: Vec<u32> = b.seeds[0].subs.iter().map(|sub| sub.index).collect();
        assert_eq!(indexes, [0, 1]);
        assert_eq!(
            wallet(&b, added[0]).address(),
            Some(a.seeds[0].sub(1).unwrap().ed25519)
        );
        assert_eq!(wallet(&b, added[0]).source.as_ref().unwrap().sub, 1);

        // No wallet is made from an account whose seed is elsewhere.
        let account = b.seeds[0].id;
        assert_eq!(
            b.open_kind(account, 0, SeedKind::Key, "Key"),
            Err(RosterError::SeedElsewhere("Treasury".into()))
        );
    }

    #[test]
    fn keys_that_arrive_twice_change_nothing() {
        let (a, seed) = device_a();
        let keys = carried(&a, seed, 0);
        let mut b = VaultData::default();
        let first = add(&mut b, &keys).unwrap();
        let before = snapshot(&b);
        assert_eq!(add(&mut b, &keys).unwrap(), first);
        assert_eq!(snapshot(&b), before);
    }

    #[test]
    fn keys_that_arrive_on_the_device_with_the_seed_are_the_wallets_there() {
        let (mut a, seed) = device_a();
        let keys = carried(&a, seed, 0);
        let before = snapshot(&a);
        let answered = add(&mut a, &keys).unwrap();
        let mine: Vec<WalletId> = [SeedKind::Key, SeedKind::Signer, ML_DSA]
            .into_iter()
            .map(|kind| a.seed_wallet(seed, 0, kind).unwrap())
            .collect();
        assert_eq!(answered, mine);
        assert_eq!(snapshot(&a), before);
        assert!(a.seeds[0].secret.is_some());
        assert!(a.seeds[0].made_here);
    }

    #[test]
    fn a_kind_missing_on_the_device_with_the_seed_is_made_from_it() {
        let (a, seed) = device_a();
        let keys = carried(&a, seed, 0);
        // Another device with the same words, and none of these wallets.
        let mut c = VaultData::default();
        let account = c.add_seed("Mine", &self::seed(), true).unwrap();
        let added = add(&mut c, &keys).unwrap();
        assert_eq!(c.seeds.len(), 1);
        assert_eq!(c.seeds[0].label, "Mine");
        for (id, kind) in added.iter().zip([SeedKind::Key, SeedKind::Signer, ML_DSA]) {
            assert_eq!(c.seed_wallet(account, 0, kind), Some(*id));
            assert_eq!(
                wallet(&c, *id).address(),
                wallet(&a, a.seed_wallet(seed, 0, kind).unwrap()).address()
            );
        }
        // Made from the seed: the Key signs here.
        assert!(wallet(&c, added[0]).kind.can_sign());
    }

    #[test]
    fn a_standalone_wallet_at_a_key_is_taken_into_the_account() {
        let (a, seed) = device_a();
        let keys = carried(&a, seed, 0);
        let mut b = VaultData::default();
        let address = a.seeds[0].subs[0].ed25519;
        let standalone = b.add_offline_wallet("Cold", address, None).unwrap();
        let added = add(&mut b, &keys).unwrap();
        assert_eq!(added[0], standalone);
        // The three that arrived and the ML-DSA-44 key's own wallet.
        assert_eq!(b.wallets.len(), 4);
        let taken = wallet(&b, standalone);
        assert_eq!(taken.label, "Cold");
        assert_eq!(taken.seed_kind(), Some(SeedKind::Key));
        assert_eq!(taken.source.as_ref().unwrap().seed, b.seeds[0].id);
    }

    #[test]
    fn a_refused_call_leaves_the_vault_as_it_was() {
        let (a, seed) = device_a();
        let keys = carried(&a, seed, 0);

        // The Key's address is a wallet of another account here: refused
        // once the account was made, and the account goes too.
        let mut b = VaultData::default();
        let id = b
            .add_offline_wallet("Elsewhere", a.seeds[0].subs[0].ed25519, None)
            .unwrap();
        b.wallets[0].source = Some(SeedSource {
            seed: SeedId::new(),
            sub: 0,
            path: None,
        });
        let before = snapshot(&b);
        assert_eq!(
            add(&mut b, &keys),
            Err(RosterError::DuplicateWallet(a.seeds[0].subs[0].ed25519))
        );
        assert_eq!(snapshot(&b), before);
        assert!(b.seeds.is_empty());
        assert_eq!(b.wallets[0].id, id);

        // A key that is not the one kept for the account.
        let mut b = VaultData::default();
        add(&mut b, &keys).unwrap();
        let before = snapshot(&b);
        let mut other = keys.clone();
        other.keys[2].key = crate::wallets::vector::new_held_key(SchemeId::MlDsa44).0;
        let refused = add(&mut b, &other).unwrap_err();
        assert!(refused.to_string().contains("ML-DSA-44"), "{refused}");
        assert_eq!(snapshot(&b), before);
    }

    #[test]
    fn what_the_single_key_path_refuses_is_refused_here() {
        let (a, seed) = device_a();
        let keys = carried(&a, seed, 0);
        let mut b = VaultData::default();
        let refuse = |b: &mut VaultData, keys: &SeedKeys| {
            let before = snapshot(b);
            let refused = add(b, keys).unwrap_err();
            assert_eq!(snapshot(b), before);
            refused
        };

        let mut short = keys.clone();
        short.keys[2].key.truncate(100);
        assert!(matches!(refuse(&mut b, &short), RosterError::BadKey(_)));

        let mut unknown = keys.clone();
        unknown.keys[2].role = KeyRole::Vector { verifier: [9; 32] };
        let why = refuse(&mut b, &unknown).to_string();
        assert!(why.contains("verifier program"), "{why}");

        let mut multisig = keys.clone();
        multisig.keys.push(WalletKey {
            role: KeyRole::Squads {
                program: 0,
                vault: 0,
            },
            label: "Squad".into(),
            key: vec![7; 32],
        });
        assert!(matches!(refuse(&mut b, &multisig), RosterError::BadKey(_)));

        let mut twice = keys.clone();
        twice.keys.push(keys.keys[0].clone());
        let why = refuse(&mut b, &twice).to_string();
        assert!(why.contains("twice"), "{why}");

        let mut mixed = keys.clone();
        mixed.keys[0].key = vec![7; 32];
        let why = refuse(&mut b, &mixed).to_string();
        assert!(why.contains("not all of one sub-account"), "{why}");

        let before = snapshot(&b);
        assert_eq!(
            b.add_seed_keys(&keys, &[String::new(), "S".into(), "V".into()], None),
            Err(RosterError::NoLabel)
        );
        assert!(b.add_seed_keys(&keys, &["K".into()], None).is_err());
        assert_eq!(snapshot(&b), before);
    }

    #[test]
    fn a_number_not_here_needs_its_ed25519_key_among_what_arrived() {
        let (a, seed) = device_a();
        let keys = carried(&a, seed, 0);
        let mut b = VaultData::default();

        // Only the ML-DSA-44 wallet: nothing gives number 0's key.
        let alone = SeedKeys {
            keys: vec![keys.keys[2].clone()],
            ..keys.clone()
        };
        let why = add(&mut b, &alone).unwrap_err().to_string();
        assert!(why.contains("Add its Key first"), "{why}");
        assert!(b.seeds.is_empty());

        // The Signer gives it: its authority is the Key.
        let signer = SeedKeys {
            keys: vec![keys.keys[1].clone()],
            ..keys.clone()
        };
        add(&mut b, &signer).unwrap();
        assert_eq!(b.seeds[0].subs[0].ed25519, a.seeds[0].subs[0].ed25519);
        // And then the ML-DSA-44 wallet joins it, with its key's own.
        add(&mut b, &alone).unwrap();
        assert_eq!(b.wallets.len(), 3);
    }

    #[test]
    fn a_number_with_no_wallet_or_not_open_shows_nothing() {
        let (mut a, seed) = device_a();
        assert_eq!(
            exportable_sub(&a, SeedId::new(), 0),
            Err(ShareError::NoSuchSeed)
        );
        assert_eq!(
            exportable_sub(&a, seed, 2).unwrap_err().to_string(),
            "Treasury has no sub-account 2 on this device."
        );
        a.open_sub(seed, 2).unwrap();
        assert_eq!(
            exportable_sub(&a, seed, 2).unwrap_err().to_string(),
            "Sub-account 2 of Treasury has no wallet on this device that another device can add."
        );
    }

    #[test]
    fn a_key_with_no_wallet_crosses_with_its_number_and_arrives_as_a_key() {
        let (mut a, seed) = device_a();
        // Number 0 has its ML-DSA-44 key through its Vector wallet; a
        // Falcon-512 key is added alone.
        a.add_key(seed, 0, SchemeId::Falcon512).unwrap();
        let falcon = a.seeds[0].subs[0]
            .key(SchemeId::Falcon512)
            .unwrap()
            .to_vec();
        let keys = carried(&a, seed, 0);
        let roles: Vec<KeyRole> = keys.keys.iter().map(|key| key.role).collect();
        assert_eq!(
            roles,
            [
                KeyRole::Address,
                KeyRole::Programmatic,
                KeyRole::Vector {
                    verifier: SchemeId::MlDsa44.verifier().to_bytes()
                },
                KeyRole::Key {
                    verifier: SchemeId::Falcon512.verifier().to_bytes()
                },
            ]
        );
        assert_eq!(keys.keys[3].key, falcon);

        // A device without the seed keeps it as a key, with no wallet.
        let mut b = VaultData::default();
        let added = add(&mut b, &keys).unwrap();
        assert_eq!(added.len(), 3);
        // The ML-DSA-44 key has its own wallet beside them; the Falcon-512
        // key none.
        assert_eq!(b.wallets.len(), 4);
        let open = b.seeds[0].sub(0).unwrap();
        assert_eq!(open.key(SchemeId::Falcon512), Some(falcon.as_slice()));
        assert!(open.key(SchemeId::MlDsa44).is_some());
        // Arriving twice changes nothing.
        let before = snapshot(&b);
        add(&mut b, &keys).unwrap();
        assert_eq!(snapshot(&b), before);

        // The device that holds the seed makes it, and it is the same.
        let mut c = VaultData::default();
        c.add_seed("Mine", &Bip39Seed::from_phrase(PHRASE, "").unwrap(), false)
            .unwrap();
        add(&mut c, &keys).unwrap();
        assert_eq!(
            c.seeds[0].sub(0).unwrap().key(SchemeId::Falcon512),
            Some(falcon.as_slice())
        );
    }

    #[test]
    fn an_ml_dsa_44_key_arrives_as_its_own_wallet_with_its_key_elsewhere() {
        use crate::wallets::record::WalletClass;
        use crate::wallets::route::{signing_route, RouteStep};
        let (a, seed) = device_a();
        let there = wallet(&a, a.seed_wallet(seed, 0, TYPED).unwrap()).clone();
        let facts = there.kind.typed_signer().unwrap().to_owned();
        let keys = carried(&a, seed, 0);
        // Nothing new travels: the key goes with its Vector wallet, as a
        // build from before sends it, and no entry names the address.
        assert!(keys
            .keys
            .iter()
            .all(|key| key.key != there.address().unwrap().to_bytes()));
        assert!(keys.keys.iter().any(|key| key.key == facts.key.0));

        let mut b = VaultData::default();
        add(&mut b, &keys).unwrap();
        let account = b.seeds[0].id;
        let id = b.seed_wallet(account, 0, TYPED).unwrap();
        let here = wallet(&b, id);
        // Derived here: the same address, key and bump as on A.
        assert_eq!(here.address(), there.address());
        assert_eq!(here.kind.typed_signer().unwrap().to_owned(), facts);
        assert_eq!(here.label, there.label);
        // Its key is elsewhere: it is no hot wallet, signs nothing here,
        // and a send from it is handed to the device that holds the key.
        assert!(here.kind.typed_signer_elsewhere());
        assert!(!here.kind.can_sign() && here.kind.can_pay());
        assert_eq!(here.kind.class(), WalletClass::Offline);
        assert_eq!(here.summary(), "ML-DSA-44 key on another device");
        assert_eq!(here.typed_signer_key().unwrap_err(), SignError::CannotSign);
        assert!(!b.local_signer_pubkeys().contains(&here.address().unwrap()));
        let route = signing_route(&b.wallets, id).unwrap();
        assert_eq!(
            route.steps,
            [RouteStep::OutsideKey {
                pubkey: here.address().unwrap()
            }]
        );
        // What a send from it is built with lays out its ML-DSA-44 entry.
        assert!(route.typed.get(&here.address().unwrap()).is_some());
        // It reads back as it was written, and the copy without secrets
        // still says its key is elsewhere.
        let read: VaultData = serde_json::from_value(snapshot(&b)).unwrap();
        assert_eq!(snapshot(&read), snapshot(&b));
        assert!(wallet(&b.without_secrets(), id)
            .kind
            .typed_signer_elsewhere());
        // A record of a key held here writes no such field.
        assert!(!serde_json::to_string(&there).unwrap().contains("elsewhere"));
        // Arriving again changes nothing.
        let before = snapshot(&b);
        add(&mut b, &keys).unwrap();
        assert_eq!(snapshot(&b), before);

        // Alone, as a key with no wallet, it gives the wallet too.
        let mut lone = keys.clone();
        lone.keys[2] = WalletKey {
            role: KeyRole::Key {
                verifier: SchemeId::MlDsa44.verifier().to_bytes(),
            },
            label: "ML-DSA-44 key".into(),
            key: facts.key.0.clone(),
        };
        let mut c = VaultData::default();
        add(&mut c, &lone).unwrap();
        let id = c.seed_wallet(c.seeds[0].id, 0, TYPED).unwrap();
        assert_eq!(wallet(&c, id).address(), there.address());

        // A device that holds the seed makes it with its key, as before.
        let mut d = VaultData::default();
        let mine = d.add_seed("Mine", &self::seed(), false).unwrap();
        add(&mut d, &keys).unwrap();
        let made = wallet(&d, d.seed_wallet(mine, 0, TYPED).unwrap());
        assert!(!made.kind.typed_signer_elsewhere());
        assert!(made.typed_signer_key().is_ok());
    }

    #[test]
    fn a_typed_signer_with_its_key_elsewhere_holds_it_once_the_seed_is_here() {
        let (a, seed) = device_a();
        let keys = carried(&a, seed, 0);
        let mut b = VaultData::default();
        add(&mut b, &keys).unwrap();
        let account = b.seeds[0].id;
        let id = b.seed_wallet(account, 0, TYPED).unwrap();
        assert!(!b.lacks_typed_signers());
        // The account's words arrive here.
        b.seeds[0].secret = a.seeds[0].secret.clone();
        assert!(b.lacks_typed_signers());
        assert!(b.give_typed_signers().is_empty());
        let held = wallet(&b, id);
        assert!(!held.kind.typed_signer_elsewhere());
        assert!(held.kind.can_sign());
        assert_eq!(
            held.typed_signer_key().unwrap().pubkey(),
            held.address().unwrap()
        );
        assert!(!b.lacks_typed_signers());
    }

    #[test]
    fn a_typed_signer_from_another_device_must_be_a_key_of_its_scheme() {
        // The key is checked, and the address is derived, never taken.
        assert!(
            WalletRecord::typed_signer_elsewhere("x", SchemeId::MlDsa44, vec![5; 1311]).is_err()
        );
        assert!(
            WalletRecord::typed_signer_elsewhere("x", SchemeId::Falcon512, vec![5; 897]).is_err()
        );
        let made =
            WalletRecord::typed_signer_elsewhere("x", SchemeId::MlDsa44, vec![5; 1312]).unwrap();
        let (address, bump) =
            crate::wallets::typed_signer::typed_signer_address(SchemeId::MlDsa44, &[5; 1312])
                .unwrap();
        assert_eq!(made.address(), Some(address));
        assert_eq!(made.kind.typed_signer().unwrap().bump, bump);
    }

    #[test]
    fn a_number_with_keys_and_no_wallet_still_shows_them() {
        let (mut a, seed) = device_a();
        a.add_key(seed, 2, SchemeId::Xmss).unwrap();
        let keys = carried(&a, seed, 2);
        let roles: Vec<KeyRole> = keys.keys.iter().map(|key| key.role).collect();
        // The Ed25519 key goes too, so the other device can open the number.
        assert_eq!(
            roles,
            [
                KeyRole::Key {
                    verifier: SchemeId::Ed25519.verifier().to_bytes()
                },
                KeyRole::Key {
                    verifier: SchemeId::Xmss.verifier().to_bytes()
                },
            ]
        );
        let mut b = VaultData::default();
        assert_eq!(add(&mut b, &keys).unwrap(), Vec::<WalletId>::new());
        assert!(b.wallets.is_empty());
        let open = b.seeds[0].sub(2).unwrap();
        assert_eq!(open.ed25519, a.seeds[0].sub(2).unwrap().ed25519);
        assert_eq!(
            open.key(SchemeId::Xmss),
            a.seeds[0].sub(2).unwrap().key(SchemeId::Xmss)
        );
    }

    #[test]
    fn a_key_that_is_not_the_one_kept_here_or_on_its_own_is_refused() {
        let (mut a, seed) = device_a();
        a.add_key(seed, 0, SchemeId::Falcon512).unwrap();
        let mut keys = carried(&a, seed, 0);
        let mut b = VaultData::default();
        add(&mut b, &keys).unwrap();
        let before = snapshot(&b);
        keys.keys[3].key[0] ^= 1;
        let refused = add(&mut b, &keys).unwrap_err().to_string();
        assert!(refused.contains("not the one"), "{refused}");
        assert_eq!(snapshot(&b), before);
        // Of the wrong length.
        keys.keys[3].key.pop();
        assert!(add(&mut b, &keys).is_err());
        // Alone, it is no wallet to add.
        let alone = KeyToAdd {
            key: keys.keys[3].clone(),
            label: "Falcon".into(),
        };
        assert!(b.add_wallet_keys(&[alone], None).is_err());
    }
}
