use super::*;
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
    for scheme in [
        SchemeId::MlDsa44,
        SchemeId::Falcon512,
        SchemeId::Winternitz,
        SchemeId::Xmss,
    ] {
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
    assert_eq!(exported.len(), 5);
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
    assert_eq!(added.len(), 5);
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
