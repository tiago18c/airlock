//! Tests of what the vault does with an account.

use super::*;
use crate::keys::signer::WalletSigner;
use crate::wallets::programmatic::programmatic_signer_address;
use crate::wallets::seed_names::default_label;
use crate::wallets::vector::VectorSigner;

const PHRASE: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon art";

fn seed() -> Bip39Seed {
    Bip39Seed::from_phrase(PHRASE, "").unwrap()
}

/// The same words under a passphrase: another account.
fn other_seed() -> Bip39Seed {
    Bip39Seed::from_phrase(PHRASE, "another").unwrap()
}

const XMSS: SeedKind = SeedKind::Vector {
    scheme: SchemeId::Xmss,
};

fn vector_kind(scheme: SchemeId) -> SeedKind {
    SeedKind::Vector { scheme }
}

fn record(data: &VaultData, id: WalletId) -> &WalletRecord {
    data.wallets.iter().find(|wallet| wallet.id == id).unwrap()
}

fn phrase_of(data: &VaultData, id: WalletId) -> Option<(u32, bool, bool)> {
    record(data, id)
        .vector_phrase()
        .map(|phrase| (phrase.index, phrase.restored, phrase.words.0.is_empty()))
}

/// What a vault holds, to compare two.
fn same(data: &VaultData) -> serde_json::Value {
    serde_json::to_value(data).unwrap()
}

fn key_address(seed: &Bip39Seed, sub: u32) -> Pubkey {
    seed.ed25519_at(&sub_account_path(sub)).unwrap().1
}

#[test]
fn an_account_keeps_its_seed_mark_and_number_0() {
    let mut data = VaultData::default();
    let id = data.add_seed("Treasury", &seed(), true).unwrap();
    let account = &data.seeds[0];
    assert_eq!(account.id, id);
    assert_eq!(account.label, "Treasury");
    assert_eq!(account.mark, SeedMark(seed().mark()));
    assert_eq!(
        account.secret.as_ref().map(|s| s.0.clone()),
        Some(seed().as_bytes().to_vec())
    );
    assert!(account.made_here);
    assert_eq!(account.subs.len(), 1);
    assert_eq!(account.subs[0].index, 0);
    assert_eq!(account.subs[0].ed25519, key_address(&seed(), 0));
    assert!(account.subs[0].keys.is_empty());

    assert_eq!(
        data.add_seed(" ", &other_seed(), false),
        Err(RosterError::NoLabel)
    );
}

#[test]
fn the_same_phrase_twice_is_one_account() {
    let mut data = VaultData::default();
    let id = data.add_seed("Treasury", &seed(), false).unwrap();
    assert_eq!(data.add_seed("Again", &seed(), true), Ok(id));
    assert_eq!(data.seeds.len(), 1);
    assert_eq!(data.seeds[0].label, "Treasury");
    assert!(!data.seeds[0].made_here);

    // A passphrase makes another account.
    let other = data.add_seed("Other", &other_seed(), false).unwrap();
    assert_ne!(other, id);
    assert_eq!(data.seeds.len(), 2);

    // An account that came without its seed keeps it once it is typed in.
    data.seeds[0].secret = None;
    assert_eq!(data.add_seed("Again", &seed(), true), Ok(id));
    assert!(data.seeds[0].secret.is_some());
    assert!(!data.seeds[0].made_here);
}

#[test]
fn sub_accounts_are_kept_in_order_with_their_ed25519_key_alone() {
    let mut data = VaultData::default();
    let id = data.add_seed("Treasury", &seed(), true).unwrap();
    data.open_sub(id, 2).unwrap();
    data.open_sub(id, 1).unwrap();
    data.open_sub(id, 2).unwrap();
    let account = &data.seeds[0];
    let numbers: Vec<u32> = account.subs.iter().map(|sub| sub.index).collect();
    assert_eq!(numbers, [0, 1, 2]);
    assert_eq!(account.subs[1].ed25519, key_address(&seed(), 1));
    assert_eq!(account.subs[2].ed25519, key_address(&seed(), 2));
    // No post-quantum key is made ahead of time.
    assert!(account.subs.iter().all(|sub| sub.keys.is_empty()));

    assert_eq!(
        data.open_sub(SeedId([9; 16]), 0),
        Err(RosterError::NoSuchSeed)
    );
}

#[test]
fn a_key_is_added_by_itself_with_no_wallet() {
    let mut data = VaultData::default();
    let id = data.add_seed("Treasury", &seed(), true).unwrap();
    // Number 1 is not open: adding a key opens it.
    assert_eq!(data.add_key(id, 1, SchemeId::Falcon512), Ok(Vec::new()));
    let open = data.seeds[0].sub(1).unwrap();
    assert_eq!(open.ed25519, key_address(&seed(), 1));
    assert_eq!(
        open.key(SchemeId::Falcon512),
        Some(
            vector::tree_key(&seed(), SchemeId::Falcon512, 1, 0)
                .unwrap()
                .0
                .as_slice()
        )
    );
    assert_eq!(open.keys.len(), 1);
    // No wallet, and nothing noted as added.
    assert!(data.wallets.is_empty());
    assert!(open.opened.is_empty());

    // Added again, it is the same, once.
    let before = data.clone();
    data.add_key(id, 1, SchemeId::Falcon512).unwrap();
    assert_eq!(same(&data), same(&before));

    // Each scheme an account makes, in any order. Only the ML-DSA-44 key
    // comes with a wallet: the one at the address it signs for itself.
    assert_eq!(data.add_key(id, 1, SchemeId::Xmss), Ok(Vec::new()));
    let own = data.add_key(id, 1, SchemeId::MlDsa44).unwrap();
    assert_eq!(data.add_key(id, 1, SchemeId::Mayo2), Ok(Vec::new()));
    assert_eq!(
        data.wallets
            .iter()
            .map(|wallet| wallet.id)
            .collect::<Vec<_>>(),
        own
    );
    assert_eq!(
        record(&data, own[0]).seed_kind(),
        Some(SeedKind::TypedSigner {
            scheme: SchemeId::MlDsa44
        })
    );
    for scheme in SEED_SCHEMES {
        assert_eq!(
            data.seeds[0].sub(1).unwrap().key(scheme),
            Some(
                vector::tree_key(&seed(), scheme, 1, 0)
                    .unwrap()
                    .0
                    .as_slice()
            ),
            "{scheme:?}"
        );
    }
}

#[test]
fn adding_a_key_is_refused_for_ed25519_and_a_seed_elsewhere() {
    let mut data = VaultData::default();
    let id = data.add_seed("Treasury", &seed(), true).unwrap();
    let before = data.clone();
    assert_eq!(
        data.add_key(id, 0, SchemeId::Ed25519),
        Err(RosterError::KeyAlwaysThere)
    );
    assert_eq!(
        data.add_key(SeedId([9; 16]), 0, SchemeId::MlDsa44),
        Err(RosterError::NoSuchSeed)
    );
    data.seeds[0].secret = None;
    let elsewhere = data.clone();
    assert_eq!(
        data.add_key(id, 0, SchemeId::MlDsa44),
        Err(RosterError::SeedElsewhere("Treasury".into()))
    );
    assert_eq!(same(&data), same(&elsewhere));
    data.seeds[0].secret = before.seeds[0].secret.clone();
    assert_eq!(same(&data), same(&before));
}

#[test]
fn a_vector_wallet_adds_its_key_and_keeps_its_own_copy() {
    let mut data = VaultData::default();
    let id = data.add_seed("Treasury", &seed(), true).unwrap();
    let added = data
        .open_kind(id, 0, vector_kind(SchemeId::Falcon512), "Falcon")
        .unwrap();
    let [wallet] = added[..] else {
        panic!("{added:?}")
    };
    let kept = data.seeds[0]
        .sub(0)
        .unwrap()
        .key(SchemeId::Falcon512)
        .unwrap()
        .to_vec();
    let settings = record(&data, wallet).kind.vector_settings().unwrap();
    assert_eq!(settings.key, kept.as_slice());
    assert!(matches!(settings.authority, Authority::Held { .. }));

    // A key added first, then its Vector wallet: the same key.
    data.add_key(id, 1, SchemeId::MlDsa44).unwrap();
    let key = data.seeds[0]
        .sub(1)
        .unwrap()
        .key(SchemeId::MlDsa44)
        .unwrap()
        .to_vec();
    let added = data
        .open_kind(id, 1, vector_kind(SchemeId::MlDsa44), "ML-DSA")
        .unwrap();
    let wallet = record(&data, *added.last().unwrap());
    assert_eq!(wallet.kind.vector_settings().unwrap().key, key.as_slice());
}

#[test]
fn a_key_is_removed_only_while_no_wallet_here_is_of_it() {
    let mut data = VaultData::default();
    let id = data.add_seed("Treasury", &seed(), true).unwrap();
    data.add_key(id, 0, SchemeId::Xmss).unwrap();
    let first = data.seeds[0]
        .sub(0)
        .unwrap()
        .key(SchemeId::Xmss)
        .unwrap()
        .to_vec();
    data.remove_key(id, 0, SchemeId::Xmss).unwrap();
    assert_eq!(data.seeds[0].sub(0).unwrap().key(SchemeId::Xmss), None);
    // A key not added is no change.
    data.remove_key(id, 0, SchemeId::Xmss).unwrap();
    // Added again from the same phrase, it is the same key.
    data.add_key(id, 0, SchemeId::Xmss).unwrap();
    assert_eq!(
        data.seeds[0].sub(0).unwrap().key(SchemeId::Xmss),
        Some(first.as_slice())
    );

    // With its Vector wallet here, it stays until that wallet goes.
    let added = data
        .open_kind(id, 0, vector_kind(SchemeId::Falcon512), "Falcon")
        .unwrap();
    let before = data.clone();
    let refused = data.remove_key(id, 0, SchemeId::Falcon512);
    assert_eq!(
        refused,
        Err(RosterError::KeyInUse {
            key: "Falcon-512",
            wallet: "Falcon".into()
        })
    );
    assert!(refused
        .unwrap_err()
        .to_string()
        .contains("Remove that wallet first"));
    assert_eq!(same(&data), same(&before));
    data.remove_wallet(added[0]);
    data.remove_key(id, 0, SchemeId::Falcon512).unwrap();
    assert_eq!(data.seeds[0].sub(0).unwrap().key(SchemeId::Falcon512), None);

    // The Ed25519 key is always there.
    assert_eq!(
        data.remove_key(id, 0, SchemeId::Ed25519),
        Err(RosterError::KeyAlwaysThere)
    );
}

#[test]
fn the_key_kind_is_named_by_its_scheme() {
    assert_eq!(SeedKind::Key.label(), "Ed25519");
    assert_eq!(SeedKind::Signer.label(), "Programmatic signer");
    assert_eq!(SeedKind::Signer.chip(), "EPS · Ed25519");
    assert_eq!(SeedKind::Key.chip(), "Ed25519");
    assert_eq!(
        default_label("Treasury", 0, None, SeedKind::Key),
        "Treasury · Ed25519"
    );
    assert_eq!(
        default_label("Treasury", 2, None, SeedKind::Signer),
        "Treasury 2 · Programmatic signer"
    );
    assert_eq!(vector_kind(SchemeId::MlDsa44).label(), "Vector · ML-DSA-44");
}

#[test]
fn each_kind_signs_for_its_own_address() {
    let mut data = VaultData::default();
    let id = data.add_seed("Treasury", &seed(), true).unwrap();
    let sub = 1;
    let key = data.open_kind(id, sub, SeedKind::Key, "Key").unwrap();
    let [key] = key[..] else { panic!("{key:?}") };
    let ed25519 = key_address(&seed(), sub);

    let wallet = record(&data, key);
    assert!(matches!(wallet.kind, WalletKind::Keypair { .. }));
    assert_eq!(wallet.signer().unwrap().pubkey(), ed25519);
    assert_eq!(wallet.address(), Some(ed25519));
    assert_eq!(wallet.seed_kind(), Some(SeedKind::Key));

    let signer = data.open_kind(id, sub, SeedKind::Signer, "Signer").unwrap();
    let [signer] = signer[..] else {
        panic!("{signer:?}")
    };
    let wallet = record(&data, signer);
    assert_eq!(
        wallet.address(),
        Some(programmatic_signer_address(&ed25519))
    );
    assert_eq!(
        wallet.kind,
        WalletRecord::programmatic("Signer", ed25519, Some(key)).kind
    );
    assert_eq!(wallet.seed_kind(), Some(SeedKind::Signer));

    for scheme in [
        SchemeId::Ed25519,
        SchemeId::MlDsa44,
        SchemeId::Falcon512,
        SchemeId::Xmss,
    ] {
        let added = data
            .open_kind(id, sub, vector_kind(scheme), scheme.label())
            .unwrap();
        // An ML-DSA-44 key's own wallet comes first, with its key.
        let wallet_id = match (scheme, &added[..]) {
            (SchemeId::MlDsa44, [own, wallet]) => {
                assert_eq!(
                    record(&data, *own).seed_kind(),
                    Some(SeedKind::TypedSigner { scheme })
                );
                *wallet
            }
            (_, [wallet]) => *wallet,
            _ => panic!("{added:?}"),
        };
        let wallet = record(&data, wallet_id);
        let held = VectorSigner::from_record(&data.wallets, wallet_id).unwrap();
        let expected = match scheme {
            SchemeId::Ed25519 => ed25519.to_bytes().to_vec(),
            SchemeId::MlDsa44 | SchemeId::Falcon512 | SchemeId::Xmss | SchemeId::Mayo2 => {
                vector::tree_key(&seed(), scheme, sub, 0).unwrap().0
            }
        };
        assert_eq!(held.key(), expected, "{scheme:?}");
        assert_eq!(
            wallet.address(),
            Some(vector::wallet_address(&vector::PROGRAM_ID, scheme, &expected).unwrap()),
            "{scheme:?}"
        );
        assert_eq!(wallet.seed_kind(), Some(vector_kind(scheme)));
        let authority = wallet.kind.vector_settings().unwrap().authority;
        match scheme {
            SchemeId::Ed25519 => {
                assert_eq!(authority, &Authority::Wallet { wallet: key });
                assert_eq!(wallet.vector_phrase(), None);
            }
            SchemeId::MlDsa44 | SchemeId::Falcon512 | SchemeId::Mayo2 => {
                assert!(matches!(authority, Authority::Held { next_leaf: 0, .. }));
                assert_eq!(wallet.vector_phrase(), None);
            }
            SchemeId::Xmss => {
                // Added with no answer: restored, whoever made the words.
                assert_eq!(phrase_of(&data, wallet_id), Some((0, true, true)));
            }
        }
        // The key the number keeps is the key the wallet holds.
        if scheme != SchemeId::Ed25519 {
            assert_eq!(
                data.seeds[0].sub(sub).unwrap().key(scheme),
                Some(expected.as_slice())
            );
        }
    }
    for wallet in &data.wallets {
        assert_eq!(
            wallet.source,
            Some(SeedSource {
                seed: id,
                sub,
                path: None
            })
        );
    }
    // The six added, and the ML-DSA-44 key's own wallet with its key.
    assert_eq!(data.seeds[0].sub(sub).unwrap().opened.len(), 7);
    assert!(data.seeds[0].sub(0).unwrap().opened.is_empty());
}

#[test]
fn a_signer_or_an_ed25519_vector_wallet_adds_the_key_first_or_uses_it() {
    for kind in [SeedKind::Signer, vector_kind(SchemeId::Ed25519)] {
        let mut data = VaultData::default();
        let id = data.add_seed("Treasury", &seed(), true).unwrap();
        let added = data.open_kind(id, 0, kind, "Wanted").unwrap();
        assert_eq!(added.len(), 2, "{kind:?}");
        let key = record(&data, added[0]);
        assert_eq!(key.seed_kind(), Some(SeedKind::Key));
        assert_eq!(key.label, "Treasury · Ed25519");
        assert_eq!(record(&data, added[1]).label, "Wanted");
        assert_eq!(record(&data, added[1]).seed_kind(), Some(kind));
        assert_eq!(data.seeds[0].subs[0].opened, [SeedKind::Key, kind]);

        // The other one finds the Key there.
        let other = match kind {
            SeedKind::Signer => vector_kind(SchemeId::Ed25519),
            _ => SeedKind::Signer,
        };
        let more = data.open_kind(id, 0, other, "Other").unwrap();
        assert_eq!(more.len(), 1);
        assert_eq!(data.wallets.len(), 3);
    }
}

#[test]
fn a_hot_wallet_at_the_keys_address_is_taken_into_the_account() {
    let mut data = VaultData::default();
    let (secret, pubkey) = seed().ed25519_at(&sub_account_path(0)).unwrap();
    let standalone = WalletRecord::from_keypair_seed("Hot", secret);
    let hot = standalone.id;
    data.wallets.push(standalone);
    let id = data.add_seed("Treasury", &seed(), false).unwrap();

    let added = data.open_kind(id, 0, SeedKind::Signer, "Signer").unwrap();
    assert_eq!(added[0], hot);
    assert_eq!(data.wallets.len(), 2);
    let taken = record(&data, hot);
    assert_eq!(taken.label, "Hot");
    assert_eq!(taken.address(), Some(pubkey));
    assert_eq!(taken.source.as_ref().map(|source| source.seed), Some(id));
    assert_eq!(record(&data, added[1]).seed_kind(), Some(SeedKind::Signer));
    assert_eq!(data.default_wallet(id, 0), Some(hot));

    // An offline wallet at that address is not a hot wallet to take in.
    let mut data = VaultData::default();
    data.add_offline_wallet("Cold", pubkey, None).unwrap();
    let id = data.add_seed("Treasury", &seed(), false).unwrap();
    assert_eq!(
        data.open_kind(id, 0, SeedKind::Key, "Key"),
        Err(RosterError::Duplicate(pubkey))
    );
    assert_eq!(data.wallets.len(), 1);
}

#[test]
fn xmss_added_with_no_answer_comes_in_restored_whoever_made_the_words() {
    // Words made here may have been typed into another device since: only
    // the person's answer makes the wallet fresh (`vector::xmss_arrival`).
    for made_here in [true, false] {
        let mut data = VaultData::default();
        let id = data.add_seed("Treasury", &seed(), made_here).unwrap();
        let added = data.open_kind(id, 0, XMSS, "Tree").unwrap()[0];
        assert_eq!(phrase_of(&data, added), Some((0, true, true)));
        data.remove_wallet(added);
        let fresh = data.open_kind_as(id, 0, XMSS, "Tree", Some(false)).unwrap()[0];
        assert_eq!(phrase_of(&data, fresh), Some((0, false, true)));
    }
}

#[test]
fn what_cannot_be_added_is_refused_and_nothing_changes() {
    let mut data = VaultData::default();
    let id = data.add_seed("Treasury", &seed(), true).unwrap();

    assert_eq!(
        data.open_kind(SeedId([9; 16]), 0, SeedKind::Key, "Key"),
        Err(RosterError::NoSuchSeed)
    );
    assert_eq!(
        data.open_kind(id, 0, SeedKind::Key, " "),
        Err(RosterError::NoLabel)
    );

    let key = data.open_kind(id, 0, SeedKind::Key, "Key").unwrap()[0];
    assert_eq!(
        data.open_kind(id, 0, SeedKind::Key, "Key"),
        Err(RosterError::Duplicate(key_address(&seed(), 0)))
    );
    let signer = data.open_kind(id, 0, SeedKind::Signer, "Signer").unwrap();
    assert!(matches!(
        data.open_kind(id, 0, SeedKind::Signer, "Signer"),
        Err(RosterError::DuplicateWallet(_))
    ));

    // Closed on chain: XMSS is not made again at that number.
    let tree = data.open_kind(id, 0, XMSS, "Tree").unwrap()[0];
    assert!(data.closed_unnoted(tree));
    data.mark_closed(tree);
    assert!(!data.closed_unnoted(tree));
    data.remove_wallet(tree);
    assert_eq!(data.seeds[0].subs[0].closed, [XMSS]);
    let refused = data.open_kind(id, 0, XMSS, "Tree");
    assert_eq!(refused, Err(RosterError::Closed("Vector · XMSS".into())));
    assert!(refused
        .unwrap_err()
        .to_string()
        .contains("another sub-account"));
    data.open_kind(id, 1, XMSS, "Tree 1").unwrap();
    // A key that never moves may be added again after a close.
    let falcon = vector_kind(SchemeId::Falcon512);
    let wallet = data.open_kind(id, 0, falcon, "Falcon").unwrap()[0];
    data.mark_closed(wallet);
    data.remove_wallet(wallet);
    data.open_kind(id, 0, falcon, "Falcon").unwrap();

    // With its seed on another device, the account makes nothing.
    let wallets = data.wallets.len();
    data.seeds[0].secret = None;
    let refused = data.open_kind(id, 2, SeedKind::Key, "Key");
    assert_eq!(refused, Err(RosterError::SeedElsewhere("Treasury".into())));
    assert!(refused.unwrap_err().to_string().contains("another device"));
    assert_eq!(
        data.open_sub(id, 2),
        Err(RosterError::SeedElsewhere("Treasury".into()))
    );
    // An open number with what it keeps needs no seed.
    data.open_sub(id, 0).unwrap();
    assert_eq!(data.wallets.len(), wallets);
    let _ = (key, signer);
}

#[test]
fn removing_an_account_removes_or_keeps_its_wallets() {
    let make = || {
        let mut data = VaultData::default();
        let id = data.add_seed("Treasury", &seed(), true).unwrap();
        let other = data.add_seed("Other", &other_seed(), true).unwrap();
        let added = data.open_kind(id, 0, SeedKind::Signer, "Signer").unwrap();
        let theirs = data.open_kind(other, 0, SeedKind::Key, "Theirs").unwrap()[0];
        (data, id, other, added, theirs)
    };

    let (mut data, id, other, added, theirs) = make();
    data.selected = Some(added[0]);
    data.remove_seed(id, SeedWallets::Remove).unwrap();
    assert_eq!(data.seeds.len(), 1);
    assert_eq!(data.seeds[0].id, other);
    let left: Vec<WalletId> = data.wallets.iter().map(|wallet| wallet.id).collect();
    assert_eq!(left, [theirs]);
    assert_eq!(data.selected, None);

    let (mut data, id, _, added, _) = make();
    data.remove_seed(id, SeedWallets::Keep).unwrap();
    assert_eq!(data.seeds.len(), 1);
    assert_eq!(data.wallets.len(), 3);
    for wallet in &added {
        let kept = record(&data, *wallet);
        assert_eq!(kept.source, None);
        assert_eq!(kept.seed_kind(), None);
    }
    // The signer still names its key's wallet.
    assert!(matches!(
        record(&data, added[1]).kind,
        WalletKind::Programmatic {
            authority: Authority::Wallet { wallet },
            ..
        } if wallet == added[0]
    ));

    // An XMSS wallet makes its next keys from the seed: the account stays
    // while it does.
    let (mut data, id, _, _, _) = make();
    data.open_kind(id, 0, XMSS, "Tree").unwrap();
    let refused = data.remove_seed(id, SeedWallets::Keep);
    assert_eq!(refused, Err(RosterError::KeepsSeed("Tree".into())));
    assert_eq!(data.seeds.len(), 2);
    assert!(data.wallets.iter().all(|wallet| wallet.source.is_some()));
    data.remove_seed(id, SeedWallets::Remove).unwrap();
    assert_eq!(data.wallets.len(), 1);

    assert_eq!(
        data.remove_seed(id, SeedWallets::Remove),
        Err(RosterError::NoSuchSeed)
    );
}

#[test]
fn a_wallet_that_holds_its_own_key_is_paid_for_by_the_accounts_key() {
    let falcon = vector_kind(SchemeId::Falcon512);
    let payer = |data: &VaultData, id: WalletId| record(data, id).kind.fee_payer();
    let mut data = VaultData::default();
    let id = data.add_seed("Treasury", &seed(), true).unwrap();

    // No Key of the account is here yet: nobody to pay.
    let alone = data.open_kind(id, 2, falcon, "Alone").unwrap()[0];
    assert_eq!(payer(&data, alone), None);

    // The account's own Key pays for a number that has no Key.
    let key = data.open_kind(id, 0, SeedKind::Key, "Key").unwrap()[0];
    let at_one = data.open_kind(id, 1, falcon, "Falcon 1").unwrap()[0];
    assert_eq!(payer(&data, at_one), Some(key));
    let at_zero = data.open_kind(id, 0, XMSS, "XMSS").unwrap()[0];
    assert_eq!(payer(&data, at_zero), Some(key));

    // A number's own Key pays for its wallets.
    let key_three = data.open_kind(id, 3, SeedKind::Key, "Key 3").unwrap()[0];
    let at_three = data.open_kind(id, 3, falcon, "Falcon 3").unwrap()[0];
    assert_eq!(payer(&data, at_three), Some(key_three));

    // A Signer and a Vector · Ed25519 wallet are paid for by the key that
    // signs for them, so none is set.
    let signer = *data
        .open_kind(id, 0, SeedKind::Signer, "Signer")
        .unwrap()
        .last()
        .unwrap();
    assert_eq!(payer(&data, signer), None);
}

#[test]
fn the_default_wallet_is_the_chosen_kind_or_its_keys_default() {
    let mut data = VaultData::default();
    let id = data.add_seed("Treasury", &seed(), true).unwrap();
    assert_eq!(data.default_wallet(id, 0), None);
    let added = data.open_kind(id, 0, SeedKind::Signer, "Signer").unwrap();
    let (key, signer) = (added[0], added[1]);
    assert_eq!(data.default_wallet(id, 0), Some(key));

    data.set_default(id, 0, Some(SeedKind::Signer));
    assert_eq!(data.seeds[0].subs[0].default, Some(SeedKind::Signer));
    assert_eq!(data.default_wallet(id, 0), Some(signer));

    // A kind not added: the Ed25519 key's default stands, which the
    // Signer chosen above became (D27).
    data.set_default(id, 0, Some(vector_kind(SchemeId::Falcon512)));
    assert_eq!(data.default_wallet(id, 0), Some(signer));
    data.set_default(id, 0, None);
    assert_eq!(data.default_wallet(id, 0), Some(signer));
    data.set_default(id, 0, Some(SeedKind::Key));
    assert_eq!(data.default_wallet(id, 0), Some(key));
    assert_eq!(data.default_wallet(id, 1), None);
}

#[test]
fn names_and_summaries_say_which_account() {
    let mut data = VaultData::default();
    let id = data.add_seed("Treasury", &seed(), true).unwrap();
    data.open_kind(id, 0, SeedKind::Key, "Key").unwrap();
    data.open_kind(id, 3, SeedKind::Signer, "Signer").unwrap();
    data.rename_seed(id, "  Vault ");
    data.rename_seed(id, " ");
    assert_eq!(data.seeds[0].label, "Vault");
    data.set_sub_label(id, 3, Some("Payroll"));
    assert_eq!(
        data.seeds[0].sub(3).unwrap().label.as_deref(),
        Some("Payroll")
    );
    data.set_sub_label(id, 3, Some(""));
    assert_eq!(data.seeds[0].sub(3).unwrap().label, None);

    let summaries = data.summaries();
    let texts: Vec<&str> = summaries.iter().map(|s| s.summary.as_str()).collect();
    assert_eq!(texts, ["Vault", "Vault 3", "Vault 3 · programmatic signer"]);
    assert_eq!(summaries[1].seed_kind, Some(SeedKind::Key));
    assert_eq!(summaries[2].seed_kind, Some(SeedKind::Signer));
    assert_eq!(summaries[2].source.as_ref().map(|s| s.sub), Some(3));

    assert_eq!(
        default_label("Vault", 0, None, SeedKind::Key),
        "Vault · Ed25519"
    );
    assert_eq!(
        default_label("Vault", 2, None, XMSS),
        "Vault 2 · Vector · XMSS"
    );
}

#[test]
fn an_xmss_wallet_of_an_account_moves_on_from_the_accounts_seed() {
    let mut data = VaultData::default();
    let id = data.add_seed("Treasury", &seed(), true).unwrap();
    let wallet = data.open_kind(id, 1, XMSS, "Tree").unwrap()[0];
    let key = |index| {
        vector::tree_key(&seed(), SchemeId::Xmss, 1, index)
            .unwrap()
            .0
    };

    // A record alone cannot reach the seed.
    let mut alone = record(&data, wallet).clone();
    assert_eq!(
        alone.prepare_vector_next_key(&[]),
        Err(crate::wallets::vector::RotationError::NoAccount(
            "Tree".into()
        ))
    );

    data.prepare_vector_next_key(wallet).unwrap();
    assert_eq!(
        record(&data, wallet).vector_prepared_next_key(),
        Some(key(1).as_slice())
    );
    data.vector_wallet_mut(wallet)
        .unwrap()
        .install_vector_next_secret(&key(1), true)
        .unwrap();
    assert_eq!(phrase_of(&data, wallet), Some((1, false, true)));
    let held = VectorSigner::from_record(&data.wallets, wallet).unwrap();
    assert_eq!(held.key(), key(1));

    // Another copy moved the account to key 2: found from the seed.
    assert_eq!(data.adopt_vector_key(wallet, &key(2), 9), Ok(Some(2)));
    assert_eq!(phrase_of(&data, wallet), Some((2, true, true)));
    let held = VectorSigner::from_record(&data.wallets, wallet).unwrap();
    assert_eq!(held.key(), key(2));

    // With the seed on another device, nothing moves on here.
    data.seeds[0].secret = None;
    assert_eq!(
        data.prepare_vector_next_key(wallet),
        Err(crate::wallets::vector::RotationError::SeedElsewhere(
            "Tree".into()
        ))
    );
}

#[test]
fn the_list_kept_outside_the_vault_holds_no_seed_and_no_key() {
    let mut data = VaultData::default();
    let id = data.add_seed("Treasury", &seed(), true).unwrap();
    data.open_kind(id, 0, SeedKind::Signer, "Signer").unwrap();
    data.open_kind(id, 0, XMSS, "Tree").unwrap();
    data.open_kind(id, 0, vector_kind(SchemeId::Falcon512), "Falcon")
        .unwrap();

    let mut secrets = vec![SecretBytes(seed().as_bytes().to_vec())];
    for wallet in &data.wallets {
        if let WalletKind::Keypair { secret_seed, .. } = &wallet.kind {
            secrets.push(secret_seed.clone());
        }
        if let WalletKind::Programmatic {
            authority: Authority::Held { secret, .. },
            ..
        } = &wallet.kind
        {
            secrets.push(secret.clone());
        }
    }
    assert_eq!(secrets.len(), 4);
    let text = serde_json::to_string(&data.without_secrets()).unwrap();
    for secret in secrets {
        let written = serde_json::to_string(&secret).unwrap();
        assert!(!text.contains(written.trim_matches('"')));
    }
    assert!(text.contains("Treasury"));
}
