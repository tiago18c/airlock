//! Tests of the typed signer wallet: its record and address, how an account
//! makes it, how it signs and pays, and where it can act.

use super::*;
use crate::book::workspace::Workspace;
use crate::ids::SeedId;
use crate::keys::derive::Bip39Seed;
use crate::keys::signer::WalletSigner;
use crate::keys::signer::ML_DSA_44_PRIVATE_KEY_LEN;
use crate::wallets::record::{Authority, WalletClass};
use crate::wallets::roster::{shareable_accounts, RosterError};
use crate::wallets::route::{refuse_payer_not_taken, signing_route, RouteError, RouteStep};
use crate::wallets::seed_rows::key_kinds;
use crate::wallets::seed_status::candidates;
use crate::wallets::seeds::SeedKind;
use crate::wallets::shared_keys::{exportable, exportable_sub};
use crate::wallets::squads::Squad;
use crate::wallets::vault::Vault;
use crate::wallets::vector::{self, tree_key, PROGRAM_ID};
use serde::{Deserialize, Serialize};
use solana_typed_signature::{
    TypedSignatures, ML_DSA_44_PUBLIC_KEY_BYTES as ML_DSA_44_PUBLIC_KEY_LEN, TYPED_SIGNER_SEED,
};
use wallet_vault::MemoryStore;

const PHRASE: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon art";

const TYPED: SeedKind = SeedKind::TypedSigner {
    scheme: SchemeId::MlDsa44,
};
const VECTOR: SeedKind = SeedKind::Vector {
    scheme: SchemeId::MlDsa44,
};

fn seed() -> Bip39Seed {
    Bip39Seed::from_phrase(PHRASE, "").unwrap()
}

/// A vault with the account of the test phrase, "Treasury".
fn vault() -> (VaultData, SeedId) {
    let mut data = VaultData::default();
    let id = data.add_seed("Treasury", &seed(), true).unwrap();
    (data, id)
}

fn record(data: &VaultData, id: WalletId) -> &WalletRecord {
    data.wallets.iter().find(|wallet| wallet.id == id).unwrap()
}

/// The vault with the typed signer wallet of number `sub` added, and its id.
fn with_typed(sub: u32) -> (VaultData, SeedId, WalletId) {
    let (mut data, seed) = vault();
    let added = data.open_kind(seed, sub, TYPED, "Quantum").unwrap();
    assert_eq!(added.len(), 1);
    (data, seed, added[0])
}

#[test]
fn only_ml_dsa_44_has_a_typed_signer_address() {
    assert_eq!(TYPED_SIGNER_SCHEMES, [SchemeId::MlDsa44]);
    for scheme in SchemeId::ALL {
        let has = typed_scheme(scheme).is_some();
        assert_eq!(has, scheme == SchemeId::MlDsa44, "{scheme:?}");
        assert_eq!(has, TYPED_SIGNER_SCHEMES.contains(&scheme));
        let (public, secret) = tree_key(&seed(), scheme, 0, 0).unwrap();
        assert_eq!(typed_signer_address(scheme, &public).is_some(), has);
        let made = WalletRecord::typed_signer("Key", scheme, public, &secret);
        match has {
            true => assert!(made.is_ok()),
            false => assert_eq!(made, Err(TypedSignerError::NoAddress(scheme))),
        }
    }
    assert!(TypedSignerError::NoAddress(SchemeId::Falcon512)
        .to_string()
        .starts_with("No Falcon-512 key has an address of its own"));
}

#[test]
fn the_address_is_the_proposals_at_the_canonical_bump() {
    let (public, secret) = tree_key(&seed(), SchemeId::MlDsa44, 0, 0).unwrap();
    assert_eq!(public.len(), ML_DSA_44_PUBLIC_KEY_LEN);
    assert_eq!(secret.len(), ML_DSA_44_PRIVATE_KEY_LEN);
    let wallet =
        WalletRecord::typed_signer("Key", SchemeId::MlDsa44, public.clone(), &secret).unwrap();
    let facts = wallet.kind.typed_signer().unwrap();
    let address = wallet.address().unwrap();

    // create_program_address([b"typed-signer", [0x01], sha256(key), [bump]],
    // system program), at the largest bump that is off the curve.
    let hash = SchemeId::key_hash(&public);
    let (expected, bump) = Pubkey::find_program_address(
        &[TYPED_SIGNER_SEED, &[0x01], &hash],
        &solana_sdk_ids::system_program::ID,
    );
    assert_eq!((address, facts.bump), (expected, bump));
    assert_eq!(
        typed_signer_address(SchemeId::MlDsa44, &public),
        Some((expected, bump))
    );
    assert!(!address.is_on_curve());
    assert_eq!(facts.address(), Some(address));
    assert_eq!((facts.entry_len(), facts.signature_len()), (3_734, 2_420));
    assert_eq!(facts.to_owned().facts(), facts);

    // It is not the Vector wallet of the same key, nor its account.
    assert_ne!(
        address,
        vector::wallet_address(&PROGRAM_ID, SchemeId::MlDsa44, &public).unwrap()
    );
    assert_ne!(
        address,
        vector::address(&PROGRAM_ID, SchemeId::MlDsa44, &public).unwrap()
    );

    // Bytes that are no key, and a private key of another public key.
    assert_eq!(
        WalletRecord::typed_signer("Key", SchemeId::MlDsa44, vec![1; 12], &secret),
        Err(TypedSignerError::BadKey(SchemeId::MlDsa44))
    );
    let (_, other) = tree_key(&seed(), SchemeId::MlDsa44, 1, 0).unwrap();
    assert_eq!(
        WalletRecord::typed_signer("Key", SchemeId::MlDsa44, public, &other),
        Err(TypedSignerError::KeyMismatch)
    );
}

#[test]
fn it_is_a_hot_key_that_signs_v2_and_pays_and_makes_no_ed25519_signature() {
    let (data, _, id) = with_typed(0);
    let wallet = record(&data, id);
    assert_eq!(wallet.kind.class(), WalletClass::Hot);
    assert!(wallet.kind.can_sign() && wallet.kind.can_pay());
    assert!(!wallet.kind.signs_ed25519() && !wallet.kind.is_ed25519_key());
    assert_eq!(wallet.kind.fee_payer(), None);
    assert_eq!(wallet.summary(), "ML-DSA-44 key");
    assert_eq!(data.summary_of(wallet), "Treasury · ML-DSA-44 key");
    assert_eq!(data.local_signer_pubkeys(), vec![wallet.address().unwrap()]);

    // No Ed25519 signer, and a key that signs a v2 message as its address.
    assert!(matches!(wallet.signer(), Err(SignError::CannotSign)));
    let key = wallet.typed_signer_key().unwrap();
    assert_eq!(key.pubkey(), wallet.address().unwrap());
    let mut signatures = TypedSignatures::new();
    key.try_sign_typed(b"message", &mut signatures).unwrap();
    let entry = signatures.first().unwrap();
    assert!(entry.verify(&wallet.address().unwrap(), b"message"));
    assert!(key.try_sign_message(b"message").is_err());
    // No other wallet has such a key.
    let hot = WalletRecord::from_keypair_seed("Hot", [1; 32]);
    assert!(matches!(hot.typed_signer_key(), Err(SignError::CannotSign)));
    assert_eq!(hot.kind.typed_signer(), None);
}

#[test]
fn adding_the_key_adds_its_wallet_of_that_key() {
    for sub in [0, 2] {
        let (mut data, seed_id) = vault();
        // The key, as the + adds it: its own wallet comes with it, under
        // its default name.
        let added = data.add_key(seed_id, sub, SchemeId::MlDsa44).unwrap();
        assert_eq!(added.len(), 1, "sub {sub}");
        let kept = data.seeds[0]
            .sub(sub)
            .unwrap()
            .key(SchemeId::MlDsa44)
            .unwrap()
            .to_vec();
        let wallet = record(&data, added[0]);
        assert_eq!(wallet.label, data.seeds[0].default_label(sub, TYPED));
        let facts = wallet.kind.typed_signer().unwrap();
        assert_eq!(facts.key, kept.as_slice());
        assert_eq!(facts.scheme, SchemeId::MlDsa44);
        assert_eq!(wallet.seed_kind(), Some(TYPED));
        assert_eq!(wallet.source.as_ref().unwrap().number(), Some(sub));
        assert_eq!(data.seed_wallet(seed_id, sub, TYPED), Some(wallet.id));
        assert_eq!(
            data.seeds[0].sub(sub).unwrap().opened,
            vec![TYPED],
            "sub {sub}"
        );
        // No Ed25519 wallet was added for it: it pays for itself.
        assert_eq!(data.wallets.len(), 1);
        // The key is named by the wallet's address.
        assert_eq!(
            SchemeId::MlDsa44.show_key(&kept),
            wallet.address().unwrap().to_string()
        );
        assert!(!data.lacks_typed_signers());

        // Added again, nothing changes and nothing is answered.
        let before = serde_json::to_value(&data).unwrap();
        assert_eq!(
            data.add_key(seed_id, sub, SchemeId::MlDsa44),
            Ok(Vec::new())
        );
        assert_eq!(serde_json::to_value(&data).unwrap(), before);

        // The key is the one the tree makes, and its Vector wallet's.
        let (public, secret) = tree_key(&seed(), SchemeId::MlDsa44, sub, 0).unwrap();
        assert_eq!(public, kept);
        let wallet = record(&data, added[0]);
        let WalletKind::TypedSigner { secret: held, .. } = &wallet.kind else {
            panic!("a typed signer");
        };
        assert_eq!(held.0, secret.to_vec());
        let vector = data.open_kind(seed_id, sub, VECTOR, "Vector").unwrap();
        assert_eq!(vector.len(), 1, "its own wallet is here already");
        let settings = record(&data, vector[0]).kind.vector_settings().unwrap();
        assert_eq!(settings.key, kept.as_slice());
        let Authority::Held {
            secret: of_vector, ..
        } = settings.authority
        else {
            panic!("a held key");
        };
        assert_eq!(of_vector.0, secret.to_vec());
    }
    // No other scheme's key comes with a wallet.
    let (mut data, seed_id) = vault();
    for scheme in [SchemeId::Falcon512, SchemeId::Mayo2] {
        assert_eq!(data.add_key(seed_id, 0, scheme), Ok(Vec::new()));
    }
    assert!(data.wallets.is_empty());
}

#[test]
fn its_vector_wallet_added_first_brings_the_key_and_its_own_wallet() {
    let (mut data, seed_id) = vault();
    let added = data.open_kind(seed_id, 1, VECTOR, "Vector").unwrap();
    // Its own wallet, under its default name, then the one asked for.
    assert_eq!(added.len(), 2);
    assert_eq!(record(&data, added[0]).seed_kind(), Some(TYPED));
    assert_eq!(record(&data, added[0]).label, "Treasury 1 · ML-DSA-44");
    assert_eq!(record(&data, added[1]).seed_kind(), Some(VECTOR));
    assert_eq!(record(&data, added[1]).label, "Vector");
    assert_eq!(data.seeds[0].sub(1).unwrap().opened, vec![TYPED, VECTOR]);
    assert!(!data.lacks_typed_signers());
    // A Vector wallet of a scheme with no address of its own adds only
    // itself.
    let falcon = SeedKind::Vector {
        scheme: SchemeId::Falcon512,
    };
    assert_eq!(
        data.open_kind(seed_id, 1, falcon, "Falcon").unwrap().len(),
        1
    );
}

/// A vault as a build before this wrote it: an ML-DSA-44 key with no
/// wallet of its own, alone and under its Vector wallet.
fn key_without_its_wallet() -> (VaultData, SeedId) {
    let (mut data, seed_id) = vault();
    data.add_key(seed_id, 0, SchemeId::MlDsa44).unwrap();
    data.add_key(seed_id, 0, SchemeId::Falcon512).unwrap();
    data.open_kind(seed_id, 1, VECTOR, "Vector").unwrap();
    data.open_kind(seed_id, 2, TYPED, "Named by hand").unwrap();
    let old: Vec<WalletId> = data
        .wallets
        .iter()
        .filter(|wallet| {
            wallet.seed_kind() == Some(TYPED)
                && wallet.source.as_ref().is_some_and(|source| source.sub < 2)
        })
        .map(|wallet| wallet.id)
        .collect();
    assert_eq!(old.len(), 2);
    for id in old {
        data.remove_wallet(id);
    }
    for sub in [0, 1] {
        data.seeds[0]
            .sub_mut(sub)
            .unwrap()
            .opened
            .retain(|kind| *kind != TYPED);
    }
    (data, seed_id)
}

#[test]
fn a_key_from_before_gets_its_wallet_and_nothing_else_changes() {
    let (mut data, seed_id) = key_without_its_wallet();
    assert!(data.lacks_typed_signers());
    let before = data.clone();
    let added = data.give_typed_signers();
    assert_eq!(added.len(), 2);
    assert!(!data.lacks_typed_signers());
    for (id, sub) in added.iter().zip([0, 1]) {
        let wallet = record(&data, *id);
        assert_eq!(wallet.seed_kind(), Some(TYPED));
        assert_eq!(wallet.source.as_ref().unwrap().number(), Some(sub));
        assert_eq!(wallet.label, data.seeds[0].default_label(sub, TYPED));
        let key = data.seeds[0]
            .sub(sub)
            .unwrap()
            .key(SchemeId::MlDsa44)
            .unwrap();
        assert_eq!(
            wallet.address(),
            typed_signer_address(SchemeId::MlDsa44, key).map(|(address, _)| address)
        );
        // It signs: its private key is the one of that public key.
        assert!(wallet.typed_signer_key().is_ok());
        assert!(data.seeds[0].sub(sub).unwrap().opened.contains(&TYPED));
    }
    // The wallets from before are as they were, in their places, and the
    // new ones come after them. The one named by hand keeps its name.
    assert_eq!(data.wallets[..before.wallets.len()], before.wallets[..]);
    assert_eq!(data.wallets.len(), before.wallets.len() + 2);
    assert_eq!(data.selected, before.selected);
    let by_hand = data.seed_wallet(seed_id, 2, TYPED).unwrap();
    assert_eq!(record(&data, by_hand).label, "Named by hand");
    // The keys are the same keys.
    for sub in [0, 1, 2] {
        assert_eq!(
            data.seeds[0].sub(sub).unwrap().keys,
            before.seeds[0].sub(sub).unwrap().keys
        );
    }
    // A second time adds nothing.
    let once = serde_json::to_value(&data).unwrap();
    assert!(data.give_typed_signers().is_empty());
    assert_eq!(serde_json::to_value(&data).unwrap(), once);
}

#[test]
fn a_key_whose_seed_is_elsewhere_gets_no_wallet_until_the_seed_arrives() {
    let (mut data, seed_id) = key_without_its_wallet();
    let secret = data.seeds[0].secret.take();
    assert!(!data.lacks_typed_signers());
    let before = serde_json::to_value(&data).unwrap();
    assert!(data.give_typed_signers().is_empty());
    assert_eq!(serde_json::to_value(&data).unwrap(), before);
    assert!(secret.is_some());

    // Its words typed in on this device: the keys that arrived get theirs.
    assert_eq!(data.add_seed("Again", &seed(), false), Ok(seed_id));
    assert!(!data.lacks_typed_signers());
    for sub in [0, 1, 2] {
        assert!(data.seed_wallet(seed_id, sub, TYPED).is_some(), "sub {sub}");
    }
}

#[test]
fn a_key_kept_that_the_seed_does_not_make_is_left_without_a_wallet() {
    let (mut data, _) = key_without_its_wallet();
    data.seeds[0]
        .sub_mut(0)
        .unwrap()
        .keep_key(SchemeId::MlDsa44, vec![7; ML_DSA_44_PUBLIC_KEY_LEN]);
    let added = data.give_typed_signers();
    // Number 1's is added, and number 0's is refused and left as it was.
    assert_eq!(added.len(), 1);
    assert_eq!(record(&data, added[0]).source.as_ref().unwrap().sub, 1);
    assert!(data.lacks_typed_signers());
}

#[test]
fn its_wallet_kept_when_its_account_was_removed_comes_back_into_it() {
    use crate::wallets::seed_ops::SeedWallets;
    let (mut data, seed_id) = vault();
    let id = data.add_key(seed_id, 0, SchemeId::MlDsa44).unwrap()[0];
    data.remove_seed(seed_id, SeedWallets::Keep).unwrap();
    assert_eq!(record(&data, id).source, None);
    let seed_id = data.add_seed("Treasury", &seed(), false).unwrap();
    assert_eq!(data.add_key(seed_id, 0, SchemeId::MlDsa44), Ok(vec![id]));
    assert_eq!(data.wallets.len(), 1);
    assert_eq!(data.seed_wallet(seed_id, 0, TYPED), Some(id));
}

#[test]
fn adding_it_adds_its_key_and_twice_is_refused_with_nothing_changed() {
    let (mut data, seed_id) = vault();
    assert_eq!(data.seeds[0].sub(0).unwrap().key(SchemeId::MlDsa44), None);
    let added = data.open_kind(seed_id, 0, TYPED, "Quantum").unwrap();
    assert!(data.seeds[0]
        .sub(0)
        .unwrap()
        .key(SchemeId::MlDsa44)
        .is_some());
    let address = record(&data, added[0]).address().unwrap();

    let before = serde_json::to_value(&data).unwrap();
    assert_eq!(
        data.open_kind(seed_id, 0, TYPED, "Again"),
        Err(RosterError::Duplicate(address))
    );
    assert_eq!(serde_json::to_value(&data).unwrap(), before);

    // A scheme with no typed signer address, and a key kept that is not
    // the one the account makes.
    let refused = data.open_kind(
        seed_id,
        0,
        SeedKind::TypedSigner {
            scheme: SchemeId::Falcon512,
        },
        "Falcon",
    );
    assert!(
        matches!(refused, Err(RosterError::BadKey(_))),
        "{refused:?}"
    );
    assert_eq!(serde_json::to_value(&data).unwrap(), before);

    let (mut tampered, seed_id) = vault();
    tampered.add_key(seed_id, 0, SchemeId::Falcon512).unwrap();
    tampered.seeds[0]
        .sub_mut(0)
        .unwrap()
        .keep_key(SchemeId::MlDsa44, vec![7; ML_DSA_44_PUBLIC_KEY_LEN]);
    let before = serde_json::to_value(&tampered).unwrap();
    assert!(matches!(
        tampered.open_kind(seed_id, 0, TYPED, "Quantum"),
        Err(RosterError::Derive(_))
    ));
    assert_eq!(serde_json::to_value(&tampered).unwrap(), before);

    // An account whose seed is elsewhere makes nothing.
    let (mut elsewhere, seed_id) = vault();
    elsewhere.seeds[0].secret = None;
    assert!(matches!(
        elsewhere.open_kind(seed_id, 0, TYPED, "Quantum"),
        Err(RosterError::SeedElsewhere(_))
    ));
}

#[test]
fn the_keys_own_wallet_goes_first_and_stands_for_its_key() {
    assert_eq!(key_kinds(SchemeId::MlDsa44), vec![TYPED, VECTOR]);
    // No other scheme's row changed.
    assert_eq!(
        key_kinds(SchemeId::Ed25519),
        vec![
            SeedKind::Key,
            SeedKind::Signer,
            SeedKind::Vector {
                scheme: SchemeId::Ed25519
            }
        ]
    );
    for scheme in [SchemeId::Falcon512, SchemeId::Xmss, SchemeId::Mayo2] {
        assert_eq!(key_kinds(scheme), vec![SeedKind::Vector { scheme }]);
    }
    assert_eq!(TYPED.key_scheme(), SchemeId::MlDsa44);
    assert_eq!(
        (TYPED.label(), TYPED.chip()),
        ("ML-DSA-44".into(), "ML-DSA-44".into())
    );

    let (mut data, seed_id) = vault();
    let added = data.open_kind(seed_id, 0, VECTOR, "Vector").unwrap();
    let (typed, vector) = (added[0], added[1]);
    assert_eq!(data.kinds_here(seed_id, 0), vec![TYPED, VECTOR]);
    // Its own wallet stands for the key (D27), until another is chosen.
    assert_eq!(
        data.key_default_wallet(seed_id, 0, SchemeId::MlDsa44),
        Some(typed)
    );
    data.set_key_default(seed_id, 0, VECTOR);
    assert_eq!(
        data.key_default_wallet(seed_id, 0, SchemeId::MlDsa44),
        Some(vector)
    );
    // With no Ed25519 wallet here, the number is stood for by this key's.
    assert_eq!(data.default_wallet(seed_id, 0), Some(vector));
}

#[test]
fn it_is_listed_where_it_would_be_before_the_keys_vector_wallet() {
    let (mut data, seed_id) = vault();
    let before = candidates(data.seeds[0].sub(0).unwrap(), &PROGRAM_ID).unwrap();
    assert!(before
        .iter()
        .all(|one| !matches!(one.kind, SeedKind::TypedSigner { .. })));
    data.add_key(seed_id, 0, SchemeId::MlDsa44).unwrap();
    data.add_key(seed_id, 0, SchemeId::Falcon512).unwrap();
    let open = data.seeds[0].sub(0).unwrap().clone();
    let listed = candidates(&open, &PROGRAM_ID).unwrap();
    let kinds: Vec<SeedKind> = listed.iter().map(|one| one.kind).collect();
    assert_eq!(
        kinds,
        vec![
            SeedKind::Key,
            SeedKind::Signer,
            SeedKind::Vector {
                scheme: SchemeId::Ed25519
            },
            SeedKind::Vector {
                scheme: SchemeId::Falcon512
            },
            TYPED,
            VECTOR,
        ]
    );
    let key = open.key(SchemeId::MlDsa44).unwrap();
    let typed = listed.iter().find(|one| one.kind == TYPED).unwrap();
    assert_eq!(
        typed.address,
        typed_signer_address(SchemeId::MlDsa44, key).unwrap().0
    );
    assert_eq!(typed.account, None);
    assert_eq!(typed.key, key);
    // It is where the wallet added with the key is.
    let added = data.seed_wallet(seed_id, 0, TYPED).unwrap();
    assert_eq!(record(&data, added).address(), Some(typed.address));
}

#[test]
fn removing_its_key_removes_it_once_the_keys_vector_wallet_is_gone() {
    let (mut data, seed_id, id) = with_typed(0);
    let address = record(&data, id).address();

    // With its Vector wallet here, the key stays, and so does its wallet.
    let vector = data.open_kind(seed_id, 0, VECTOR, "Vector").unwrap();
    assert_eq!(vector.len(), 1);
    let before = serde_json::to_value(&data).unwrap();
    let refused = data.remove_key(seed_id, 0, SchemeId::MlDsa44);
    assert_eq!(
        refused,
        Err(RosterError::KeyInUse {
            key: "ML-DSA-44",
            wallet: "Vector".into()
        })
    );
    assert_eq!(
        refused.unwrap_err().to_string(),
        "Vector is the Vector wallet of this ML-DSA-44 key. Remove that wallet first."
    );
    assert_eq!(serde_json::to_value(&data).unwrap(), before);

    // The Vector wallet gone, the key and its own wallet go together, and
    // what pointed at the wallet is cleared as for any wallet removed.
    data.remove_wallet(vector[0]);
    data.selected = Some(id);
    assert_eq!(data.remove_key(seed_id, 0, SchemeId::MlDsa44), Ok(Some(id)));
    assert!(data.wallets.is_empty());
    assert_eq!(data.selected, None);
    assert_eq!(data.seeds[0].sub(0).unwrap().key(SchemeId::MlDsa44), None);
    assert!(!data.lacks_typed_signers());
    // A key not added is no change.
    assert_eq!(data.remove_key(seed_id, 0, SchemeId::MlDsa44), Ok(None));

    // Added again, it is the same key at the same address.
    let again = data.add_key(seed_id, 0, SchemeId::MlDsa44).unwrap();
    assert_eq!(record(&data, again[0]).address(), address);
}

#[test]
fn it_is_named_for_its_number_and_scheme_and_follows_a_rename() {
    let (mut data, seed_id) = vault();
    assert_eq!(
        data.seeds[0].default_label(0, TYPED),
        "Treasury · ML-DSA-44"
    );
    assert_eq!(
        data.seeds[0].default_label(1, TYPED),
        "Treasury 1 · ML-DSA-44"
    );
    let label = data.seeds[0].default_label(0, TYPED);
    let id = data.open_kind(seed_id, 0, TYPED, &label).unwrap()[0];
    let followed = data.rename_seed(seed_id, "Ops");
    assert_eq!(followed.len(), 1);
    assert_eq!(record(&data, id).label, "Ops · ML-DSA-44");
    assert_eq!(followed[0].address, record(&data, id).address());
}

#[test]
fn it_signs_for_itself_and_pays_for_a_vector_wallet_and_a_signer() {
    let (mut data, seed_id, id) = with_typed(0);
    let address = record(&data, id).address().unwrap();
    let route = signing_route(&data.wallets, id).unwrap();
    assert_eq!(route.address, address);
    assert_eq!(
        route.steps,
        vec![RouteStep::Key {
            wallet: id,
            pubkey: address
        }]
    );
    assert_eq!(route.fee_payer, Some((id, address)));
    assert_eq!(route.signing_key(), Some(address));
    assert!(route.is_local());
    assert_eq!(route.durable_nonce, None);

    // The same key's Vector wallet: nothing pays until one is set, since no
    // Ed25519 key of the account is here, and the typed signer may.
    let vector = data.open_kind(seed_id, 0, VECTOR, "Vector").unwrap()[0];
    assert_eq!(
        signing_route(&data.wallets, vector).unwrap().fee_payer,
        None
    );
    data.wallets
        .iter_mut()
        .find(|wallet| wallet.id == vector)
        .unwrap()
        .kind
        .set_fee_payer(Some(id));
    let route = signing_route(&data.wallets, vector).unwrap();
    assert_eq!(route.fee_payer, Some((id, address)));
    assert!(route.is_local());

    // With the account's Ed25519 key here, a new Vector wallet's default
    // payer is still that key.
    let key = data.open_kind(seed_id, 0, SeedKind::Key, "Key").unwrap()[0];
    assert_eq!(data.seed_fee_payer(seed_id, 0), Some(key));

    // A programmatic signer of that key, paid by the typed signer.
    let signer = data
        .open_kind(seed_id, 0, SeedKind::Signer, "Signer")
        .unwrap()[0];
    data.wallets
        .iter_mut()
        .find(|wallet| wallet.id == signer)
        .unwrap()
        .kind
        .set_fee_payer(Some(id));
    assert_eq!(
        signing_route(&data.wallets, signer).unwrap().fee_payer,
        Some((id, address))
    );

    // Removing it clears what pointed at it.
    data.remove_wallet(id);
    assert_eq!(record(&data, vector).kind.fee_payer(), None);
    assert_eq!(record(&data, signer).kind.fee_payer(), None);
}

#[test]
fn it_is_no_authority_and_no_member_of_a_multisig() {
    let (mut data, _, id) = with_typed(0);
    let address = record(&data, id).address().unwrap();
    let not_ed25519 = RouteError::NotEd25519 {
        wallet: "Quantum".into(),
        scheme: "ML-DSA-44",
    };
    assert_eq!(
        not_ed25519.to_string(),
        "Quantum is an ML-DSA-44 key, which signs only for its own address. Pick an Ed25519 key."
    );

    let mut squad = WalletRecord::squads(
        "Treasury",
        Squad::v4(&Pubkey::new_from_array([9; 32])),
        vec![address],
        1,
    );
    squad.kind.set_member_wallet(Some(id));
    let squad_id = squad.id;
    data.wallets.push(squad);
    assert_eq!(
        signing_route(&data.wallets, squad_id),
        Err(not_ed25519.clone())
    );

    let signer = WalletRecord::programmatic("Signer", address, Some(id));
    let signer_id = signer.id;
    data.wallets.push(signer);
    assert_eq!(
        signing_route(&data.wallets, signer_id),
        Err(not_ed25519.clone())
    );

    let vector = WalletRecord::vector(
        "Vector",
        SchemeId::Ed25519,
        PROGRAM_ID,
        address.to_bytes().to_vec(),
        Authority::Wallet { wallet: id },
    );
    let vector_id = vector.id;
    data.wallets.push(vector);
    assert_eq!(signing_route(&data.wallets, vector_id), Err(not_ed25519));
    // Nor does the vault sign for that Vector account.
    assert!(vector::held_vector_accounts(&data.wallets).is_empty());
    // It is no key a Vector account can be moved to as an Ed25519 key.
    assert!(data
        .migration_targets(vector_id)
        .iter()
        .all(|target| target.key != address.to_bytes()));
    // Nor for a Vector wallet of a vault where no Vector wallet names its
    // address as a key: its address is offered as no Ed25519 key.
    let (mut data, seed_id, id) = with_typed(0);
    let address = data
        .wallets
        .iter()
        .find(|wallet| wallet.id == id)
        .and_then(|wallet| wallet.address())
        .unwrap();
    let vector_id = *data
        .open_kind(seed_id, 0, VECTOR, "Vector")
        .unwrap()
        .last()
        .unwrap();
    // The account's Ed25519 key is one: there is something to choose.
    data.open_kind(seed_id, 0, SeedKind::Key, "Key").unwrap();
    let targets = data.migration_targets(vector_id);
    assert!(!targets.is_empty());
    assert!(targets.iter().all(|target| target.key != address.to_bytes()
        && target.target != crate::wallets::vector_wallets::MigrationTarget::Wallet(id)));
}

#[test]
fn the_directory_holds_the_vaults_typed_signers_and_nothing_else() {
    let (mut data, seed_id, id) = with_typed(0);
    data.open_kind(seed_id, 0, SeedKind::Key, "Key").unwrap();
    data.open_kind(seed_id, 0, VECTOR, "Vector").unwrap();
    let other = data.open_kind(seed_id, 1, TYPED, "Quantum 1").unwrap()[0];
    let directory = data.typed_signers();
    let (first, second) = (
        record(&data, id).address().unwrap(),
        record(&data, other).address().unwrap(),
    );
    assert_eq!(directory.len(), 2);
    assert_eq!(directory.addresses().copied().collect::<Vec<_>>(), {
        let mut both = vec![first, second];
        both.sort();
        both
    });
    assert_eq!(
        directory.get(&first),
        record(&data, id)
            .kind
            .typed_signer()
            .unwrap()
            .description()
            .as_ref()
    );
    assert_eq!(directory.get(&first).unwrap().address().unwrap(), first);
    // A transaction is v2 exactly when one of them has to sign.
    let ed25519 = data.seeds[0].sub(0).unwrap().ed25519;
    assert!(directory.makes_v2(&[ed25519, second]));
    assert!(!directory.makes_v2(&[ed25519]));
    assert_eq!(typed_signers_of(&data.wallets), directory);
    assert!(VaultData::default().typed_signers().is_empty());
    // A copy without secrets still describes them: a locked vault builds.
    assert_eq!(data.without_secrets().typed_signers(), directory);
}

#[test]
fn it_acts_on_a_custom_network_only() {
    for cluster in [Cluster::MainnetBeta, Cluster::Devnet, Cluster::Testnet] {
        assert!(!cluster.takes_typed_signers(), "{cluster:?}");
    }
    let custom = Cluster::custom("lab", "http://127.0.0.1:8899").unwrap();
    assert!(custom.takes_typed_signers());
    // A custom RPC whose node answered as a public cluster is that cluster.
    let Cluster::Custom { name, rpc_url, .. } = custom else {
        panic!("custom");
    };
    for known in [
        crate::cluster::KnownCluster::MainnetBeta,
        crate::cluster::KnownCluster::Devnet,
        crate::cluster::KnownCluster::Testnet,
    ] {
        let public = Cluster::Custom {
            name: name.clone(),
            rpc_url: rpc_url.clone(),
            known: Some(known),
        };
        assert!(!public.takes_typed_signers(), "{known:?}");
    }
    assert_eq!(
        cannot_act_note(SchemeId::MlDsa44),
        "This network does not take ML-DSA-44 signatures yet (SIMD-0759). Nothing sent to this address can be moved until it does."
    );
}

/// A wallet whose fee payer is a typed signer is refused where the network
/// takes no v2 transaction, when its route is resolved: before anything is
/// built or signed. On a custom network, and with another payer, it goes on.
#[test]
fn a_typed_fee_payer_is_refused_where_the_network_does_not_take_it() {
    let (mut data, seed_id, id) = with_typed(0);
    let vector = data.open_kind(seed_id, 0, VECTOR, "Vector").unwrap()[0];
    let custom = Cluster::custom("lab", "http://127.0.0.1:8899").unwrap();

    // No payer set: nothing to refuse.
    let unpaid = signing_route(&data.wallets, vector).unwrap();
    assert_eq!(
        refuse_payer_not_taken(&data.wallets, &unpaid, &Cluster::Devnet),
        Ok(())
    );

    data.wallets
        .iter_mut()
        .find(|wallet| wallet.id == vector)
        .unwrap()
        .kind
        .set_fee_payer(Some(id));
    let paid = signing_route(&data.wallets, vector).unwrap();
    let own = signing_route(&data.wallets, id).unwrap();
    for route in [&paid, &own] {
        assert_eq!(
            refuse_payer_not_taken(&data.wallets, route, &custom),
            Ok(())
        );
        for cluster in [Cluster::MainnetBeta, Cluster::Devnet, Cluster::Testnet] {
            let refused = refuse_payer_not_taken(&data.wallets, route, &cluster).unwrap_err();
            assert_eq!(
                refused,
                RouteError::PayerNotTaken {
                    payer: "Quantum".into(),
                    scheme: "ML-DSA-44",
                }
            );
            assert_eq!(
                refused.to_string(),
                "Quantum pays the fees here, and it cannot on this network, which does not take ML-DSA-44 signatures yet (SIMD-0759). Choose another fee payer in the wallet's Settings."
            );
        }
    }
}

#[test]
fn a_copy_without_secrets_keeps_its_address_and_cannot_sign() {
    let (data, _, id) = with_typed(0);
    let wallet = record(&data, id);
    let copy = wallet.without_secrets();
    assert_eq!(copy.address(), wallet.address());
    assert_eq!(copy.kind.typed_signer(), wallet.kind.typed_signer());
    assert!(matches!(
        copy.typed_signer_key(),
        Err(SignError::CannotSign)
    ));
    let WalletKind::TypedSigner { secret, .. } = &copy.kind else {
        panic!("a typed signer");
    };
    assert!(secret.0.is_empty());
    let private = serde_json::to_string(&match &wallet.kind {
        WalletKind::TypedSigner { secret, .. } => secret.clone(),
        _ => unreachable!(),
    })
    .unwrap();
    let text = serde_json::to_string(&data.without_secrets()).unwrap();
    assert!(!text.contains(private.trim_matches('"')));
    // Its summary carries the key, and no contract.
    let summary = &data.summaries()[0];
    assert_eq!(summary.contract, None);
    assert_eq!(
        summary.typed_signer.as_ref().map(TypedKey::facts),
        wallet.kind.typed_signer()
    );
    assert_eq!(summary.seed_kind, Some(TYPED));
}

#[test]
fn it_is_not_shown_to_a_site_and_not_exported_to_another_device() {
    let (mut data, seed_id, id) = with_typed(0);
    let address = record(&data, id).address().unwrap();
    let mut workspace = Workspace::default();
    // Named in the book as a wallet of this device, as adding it does.
    workspace.book.insert_account(
        address,
        "Quantum",
        crate::book::address_book::Origin::Derived,
        Some(id),
    );
    assert!(shareable_accounts(Some(&data), &workspace).is_empty());

    let key = data.open_kind(seed_id, 0, SeedKind::Key, "Key").unwrap()[0];
    let shown = shareable_accounts(Some(&data), &workspace);
    assert_eq!(shown.len(), 1);
    assert_eq!(Some(shown[0].pubkey), record(&data, key).address());

    // Export public keys: the Key goes, and the ML-DSA-44 key as a key with
    // no wallet, as before the wallet existed. The typed signer does not.
    let summaries = data.summaries();
    let listed = exportable(&summaries);
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, key);
    let with_wallet = exportable_sub(&data, seed_id, 0).unwrap();
    data.remove_wallet(id);
    assert_eq!(exportable_sub(&data, seed_id, 0).unwrap(), with_wallet);
    assert_eq!(with_wallet.keys.len(), 2);
}

/// A document of format `N` as a build of that format reads it.
#[derive(Clone, Default, Serialize, Deserialize)]
struct Written<const N: u32>(serde_json::Value);

impl<const N: u32> wallet_vault::Document for Written<N> {
    const FORMAT: u32 = N;
}

#[test]
fn a_vault_with_one_is_format_5_which_an_earlier_build_refuses_whole() {
    let (data, _, id) = with_typed(0);
    let store = std::sync::Arc::new(MemoryStore::new());
    let mut vault: Vault<_> = Vault::new(store.clone());
    vault.create("pw").unwrap();
    vault.change(|held| *held = data.clone()).unwrap();
    vault.lock();

    // It reads back as it was, key and all, and signs.
    vault.unlock("pw").unwrap();
    let back = vault.data().unwrap();
    assert_eq!(back.wallets, data.wallets);
    assert_eq!(back.seeds, data.seeds);
    assert!(record(back, id).typed_signer_key().is_ok());
    let saved = serde_json::to_value(record(back, id)).unwrap();
    assert_eq!(saved["kind"]["type"], "typedSigner");
    assert_eq!(saved["kind"]["scheme"], "mlDsa44");
    assert!(saved["kind"]["bump"].is_u64());
    assert_eq!(
        serde_json::to_value(&back.seeds[0].subs[0].opened).unwrap(),
        serde_json::json!([{ "type": "typedSigner", "scheme": "mlDsa44" }])
    );
    vault.lock();

    // A build of format 4 does not open it, and changes nothing.
    use wallet_vault::VaultStore;
    let file = store.load().unwrap();
    let mut older: wallet_vault::Vault<_, Written<4>> = wallet_vault::Vault::new(store.clone());
    assert!(matches!(
        older.unlock("pw"),
        Err(wallet_vault::VaultError::OtherFormat {
            found: 5,
            expected: 4
        })
    ));
    assert_eq!(store.load().unwrap(), file);
    // Had it read the document, it could not have: the record's type is
    // one it does not know.
    let mut as_4 = serde_json::to_value(&data).unwrap();
    as_4["wallets"][0]["kind"]["type"] = "somethingNewer".into();
    assert!(serde_json::from_value::<VaultData>(as_4).is_err());
}

#[test]
fn a_format_4_vault_is_brought_to_5_with_nothing_in_it_changed() {
    let (mut data, seed_id) = vault();
    data.open_kind(seed_id, 0, SeedKind::Key, "Key").unwrap();
    data.open_kind(seed_id, 0, VECTOR, "Vector").unwrap();
    let document = serde_json::to_value(&data).unwrap();

    let store = std::sync::Arc::new(MemoryStore::new());
    let mut written: wallet_vault::Vault<_, Written<4>> = wallet_vault::Vault::new(store.clone());
    written.create("pw").unwrap();
    written.change(|held| held.0 = document.clone()).unwrap();
    written.lock();

    let mut vault: Vault<_> = Vault::new(store.clone());
    vault.unlock("pw").unwrap();
    assert_eq!(
        serde_json::to_value(vault.data().unwrap()).unwrap(),
        document
    );
    vault.lock();

    // Saved at once as format 5, the same document.
    let mut saved: wallet_vault::Vault<_, Written<5>> = wallet_vault::Vault::new(store.clone());
    saved.unlock("pw").unwrap();
    assert_eq!(saved.data().unwrap().0, document);
    assert!(matches!(
        written.unlock("pw"),
        Err(wallet_vault::VaultError::OtherFormat {
            found: 5,
            expected: 4
        })
    ));
}

#[test]
fn what_the_keys_vector_wallet_signs_is_no_v2_message() {
    // One key, two wallets: the Vector wallet's key signs the 39 bytes
    // "vector:" || message, and the typed signer a v2 message, which starts
    // with 0x82 and is longer. So a signature made for one is over bytes
    // the other never takes.
    let (mut data, seed_id, id) = with_typed(0);
    data.open_kind(seed_id, 0, VECTOR, "Vector").unwrap();
    let typed = record(&data, id).typed_signer_key().unwrap();
    let held = vector::local_vector_keys(&data.wallets);
    assert_eq!(held.len(), 1);
    assert_eq!(held[0].signer.key(), typed.public_key().to_vec());

    let named = vector::signed_message(&[7u8; 32]);
    assert_eq!(named.len(), 39);
    assert!(named.starts_with(b"vector:"));
    assert_ne!(named[0], solana_message::v2::V2_PREFIX);
    assert!(!matches!(
        wincode::deserialize::<solana_message::VersionedMessage>(&named),
        Ok(solana_message::VersionedMessage::V2(_))
    ));

    // The shortest v2 message this key signs is longer than 39 bytes.
    let directory = data.typed_signers();
    let compiled = crate::tx::builder::compile_for_signers(
        typed.pubkey(),
        Vec::new(),
        None,
        Some(crate::fixtures::blockhash(1)),
        Default::default(),
        &directory,
    )
    .unwrap();
    assert_eq!(compiled.message[0], solana_message::v2::V2_PREFIX);
    assert!(compiled.message.len() > named.len());
}
