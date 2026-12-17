//! Accounts through the session: added from words, their wallets added and
//! named, and kept grouped while the vault is locked.

use super::super::vault::tests::Window;
use super::*;
use app_core::storage::WALLETS_FILE;
use app_core::testing::{kit, kit_on};
use wallet_core::{Origin, SeedSource};

const PHRASE: &str =
    "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";

/// A window on an unlocked vault holding the account of [`PHRASE`].
fn with_account() -> (Window, SeedId) {
    let window = Window::new();
    window.kit.core.create_vault("pw").unwrap();
    let added = window
        .read(|session| session.add_seed("Treasury", PHRASE, "", true))
        .unwrap();
    assert!(added.new);
    (window, added.id)
}

async fn open_kind(
    window: &mut Window,
    seed: SeedId,
    sub: u32,
    kind: SeedKind,
    label: &str,
) -> Result<Vec<WalletId>, EnrollError> {
    let session = window.session;
    let label = label.to_string();
    window
        .run(async move { session.open_kind(seed, sub, kind, &label).await })
        .await
}

fn view(window: &Window) -> Arc<WalletsView> {
    window.read(|session| (session.wallets)())
}

#[tokio::test]
async fn an_account_and_its_wallets_stay_grouped_while_locked() {
    let (mut window, seed) = with_account();
    let key = open_kind(&mut window, seed, 0, SeedKind::Key, "Treasury · Ed25519")
        .await
        .unwrap();
    assert_eq!(key.len(), 1);
    // The Key is there, so the Signer adds only itself.
    let signer = open_kind(&mut window, seed, 0, SeedKind::Signer, "Treasury · Signer")
        .await
        .unwrap();
    assert_eq!(signer.len(), 1);

    let open = view(&window);
    assert_eq!(open.seeds.len(), 1);
    assert_eq!(open.seeds[0].id, seed);
    assert!(open.seeds[0].secret.is_none());
    let source = Some(SeedSource {
        seed,
        sub: 0,
        path: None,
    });
    let of = |view: &WalletsView, id: WalletId| {
        view.summaries
            .iter()
            .find(|wallet| wallet.id == id)
            .cloned()
            .unwrap()
    };
    assert_eq!(of(&open, key[0]).source, source);
    assert_eq!(of(&open, key[0]).seed_kind, Some(SeedKind::Key));
    assert_eq!(of(&open, signer[0]).seed_kind, Some(SeedKind::Signer));

    // The address book names both, made from the account.
    let book = window.read(|session| (session.book)());
    let key_entry = book.get(&of(&open, key[0]).address.unwrap()).unwrap();
    assert_eq!(key_entry.label, "Treasury · Ed25519");
    assert_eq!(key_entry.origin, Origin::Derived);
    assert_eq!(key_entry.wallet_id, Some(key[0]));
    let signer_entry = book.get(&of(&open, signer[0]).address.unwrap()).unwrap();
    assert_eq!(signer_entry.label, "Treasury · Signer");
    assert_eq!(signer_entry.origin, Origin::Derived);

    window.session.lock();
    assert_eq!(window.state(), VaultState::Locked);
    let locked = view(&window);
    assert_eq!(locked.seeds, open.seeds);
    assert_eq!(locked.summaries, open.summaries);
    assert_eq!(of(&locked, signer[0]).source, source);

    // Nothing of an account changes while locked.
    let tried = window.read(|session| session.rename_seed(seed, "Ops"));
    assert!(matches!(tried, Err(EnrollError::Locked)));
}

#[tokio::test]
async fn the_same_words_again_are_the_same_account_and_add_nothing() {
    let (mut window, seed) = with_account();
    open_kind(&mut window, seed, 0, SeedKind::Key, "Key")
        .await
        .unwrap();
    let before = view(&window);

    let spaced = PHRASE.replace(' ', "  ");
    let again = window
        .read(|session| session.add_seed("Other", &spaced, "", false))
        .unwrap();
    assert_eq!(
        again,
        AddedSeed {
            id: seed,
            new: false
        }
    );
    let after = view(&window);
    assert_eq!(after.seeds, before.seeds);
    assert_eq!(after.summaries, before.summaries);

    // Another passphrase is another account.
    let other = window
        .read(|session| session.add_seed("Other", PHRASE, "pass", false))
        .unwrap();
    assert!(other.new);
    assert_ne!(other.id, seed);

    let wrong = window
        .read(|session| session.add_seed("Wrong", &PHRASE.replace("about", "abandon"), "", false))
        .unwrap_err();
    assert_eq!(
        wrong.to_string(),
        "These words are not a recovery phrase. Check each word and their order."
    );
}

#[tokio::test]
async fn sub_accounts_open_in_order_and_their_kinds_are_kept() {
    let (mut window, seed) = with_account();
    assert_eq!(window.read(|session| session.next_sub(seed)), Some(1));
    let session = window.session;
    window
        .run(async move { session.open_sub(seed, 1).await })
        .await
        .unwrap();
    assert_eq!(window.read(|session| session.next_sub(seed)), Some(2));
    let one = window.read(|session| session.seed_sub(seed, 1)).unwrap();
    assert!(one.keys.is_empty());

    window
        .read(|session| session.set_sub_label(seed, 1, Some("Payroll")))
        .unwrap();
    window
        .read(|session| session.set_default(seed, 1, Some(SeedKind::Signer)))
        .unwrap();
    window
        .read(|session| session.rename_seed(seed, "Ops"))
        .unwrap();
    let account = view(&window).seeds[0].clone();
    assert_eq!(account.label, "Ops");
    let one = account.sub(1).unwrap();
    assert_eq!(one.label.as_deref(), Some("Payroll"));
    assert_eq!(one.default, Some(SeedKind::Signer));

    let wallets = open_kind(&mut window, seed, 1, SeedKind::Key, "Payroll · Ed25519")
        .await
        .unwrap();
    // The key's own wallet made its row's default moves the number's
    // default, the Signer chosen above, which is not here, to it.
    window
        .read(|session| session.set_key_default(seed, 1, SeedKind::Key))
        .unwrap();
    let one = view(&window).seeds[0].sub(1).unwrap().clone();
    assert_eq!(one.key_defaults, vec![SeedKind::Key]);
    assert_eq!(one.default, Some(SeedKind::Key));
    window
        .read(|session| session.mark_closed(wallets[0]))
        .unwrap();
    assert_eq!(
        view(&window).seeds[0].sub(1).unwrap().closed,
        vec![SeedKind::Key]
    );
}

#[tokio::test]
async fn removing_an_account_with_its_wallets_removes_them_as_removing_a_wallet_does() {
    let (mut window, seed) = with_account();
    let key = open_kind(&mut window, seed, 0, SeedKind::Key, "Key")
        .await
        .unwrap()[0];
    let address = view(&window)
        .summaries
        .iter()
        .find(|wallet| wallet.id == key)
        .and_then(|wallet| wallet.address)
        .unwrap();
    window
        .run({
            let session = window.session;
            async move { session.select_wallet(key) }
        })
        .await
        .unwrap();
    window
        .kit
        .core
        .with_wallets(|data| assert_eq!(data.unwrap().selected, Some(key)));

    window
        .read(|session| session.remove_seed(seed, SeedWallets::Remove))
        .unwrap();
    let after = view(&window);
    assert!(after.seeds.is_empty());
    assert!(after.summaries.is_empty());
    assert_eq!(after.selected, None);
    window
        .kit
        .core
        .with_wallets(|data| assert_eq!(data.unwrap().selected, None));
    // The address stays in the book, no longer tied to a wallet.
    let book = window.read(|session| (session.book)());
    assert_eq!(book.get(&address).unwrap().wallet_id, None);
}

#[tokio::test]
async fn the_copy_on_disk_holds_no_seed() {
    let (mut window, seed) = with_account();
    open_kind(&mut window, seed, 0, SeedKind::Key, "Key")
        .await
        .unwrap();
    let copy = String::from_utf8(window.kit.storage.read(WALLETS_FILE).unwrap()).unwrap();
    let kept: serde_json::Value = serde_json::from_str(&copy).unwrap();
    let account = &kept["seeds"][0];
    assert_eq!(account["label"], "Treasury");
    assert!(account.get("mark").is_some());
    assert!(account.get("secret").is_none());

    let bytes = Bip39Seed::from_phrase(PHRASE, "").unwrap();
    let secret =
        serde_json::to_string(&wallet_vault::SecretBytes(bytes.as_bytes().to_vec())).unwrap();
    assert!(!copy.contains(secret.trim_matches('"')));
    assert!(!copy.contains("abandon"));
}

#[tokio::test]
async fn a_copy_kept_before_accounts_existed_still_reads() {
    let before = kit();
    before.core.create_vault("pw").unwrap();
    let hot = WalletRecord::from_keypair_seed("Hot", [7; 32]);
    let signers = vec![NewSigner {
        pubkey: hot.address().unwrap(),
        label: hot.label.clone(),
        origin: Origin::Imported,
        wallet: hot,
    }];
    before
        .core
        .enroll(
            "add_signers",
            |data| data.add_signers(&signers),
            |book, _| wallet_core::name_signers(book, &signers),
        )
        .unwrap();
    let copy = before.storage.read(WALLETS_FILE).unwrap();
    assert!(!String::from_utf8_lossy(&copy).contains("seeds"));

    let after = kit_on(before.storage.clone());
    assert_eq!(*after.core.slices().vault.get(), VaultState::Locked);
    let view = after.core.slices().wallets.get();
    assert!(view.seeds.is_empty());
    assert_eq!(view.summaries.len(), 1);
}

#[tokio::test]
async fn post_quantum_keys_are_added_one_by_one_and_listed_while_locked() {
    use wallet_core::vector::SchemeId;
    let (mut window, seed) = with_account();
    let session = window.session;
    window
        .run(async move { session.add_key(seed, 0, SchemeId::Falcon512).await })
        .await
        .unwrap();
    let zero = window.read(|session| session.seed_sub(seed, 0)).unwrap();
    assert!(zero.key(SchemeId::Falcon512).is_some());
    assert!(zero.key(SchemeId::MlDsa44).is_none());
    // A key is no wallet.
    assert!(view(&window).summaries.is_empty());

    // Refused where the person sees it, and nothing changes.
    let refused = window
        .run(async move { session.add_key(seed, 0, SchemeId::Ed25519).await })
        .await;
    assert!(refused.is_err());

    // Removed, and added again the same.
    let kept = zero.key(SchemeId::Falcon512).unwrap().to_vec();
    window
        .read(|session| session.remove_key(seed, 0, SchemeId::Falcon512))
        .unwrap();
    assert!(window
        .read(|session| session.seed_sub(seed, 0))
        .unwrap()
        .key(SchemeId::Falcon512)
        .is_none());
    window
        .run(async move { session.add_key(seed, 0, SchemeId::Falcon512).await })
        .await
        .unwrap();

    // The copy kept outside the vault lists it while locked.
    window.session.lock();
    let locked = window.read(|session| session.seed_sub(seed, 0)).unwrap();
    assert_eq!(locked.key(SchemeId::Falcon512), Some(kept.as_slice()));
    assert!(view(&window).seeds[0].secret.is_none());
}

#[tokio::test]
async fn an_ml_dsa_44_key_is_added_with_its_wallet_and_removed_with_it() {
    use wallet_core::vector::SchemeId;
    let typed = SeedKind::TypedSigner {
        scheme: SchemeId::MlDsa44,
    };
    let (mut window, seed) = with_account();
    let session = window.session;
    let added = window
        .run(async move { session.add_key(seed, 0, SchemeId::MlDsa44).await })
        .await
        .unwrap();
    // One step adds the key and the wallet at the address it signs for
    // itself, listed and named in the address book.
    assert_eq!(added.len(), 1);
    let zero = window.read(|session| session.seed_sub(seed, 0)).unwrap();
    let key = zero.key(SchemeId::MlDsa44).unwrap().to_vec();
    let (address, _) = wallet_core::typed_signer_address(SchemeId::MlDsa44, &key).unwrap();
    let listed = view(&window).summaries.clone();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, added[0]);
    assert_eq!(listed[0].seed_kind, Some(typed));
    assert_eq!(listed[0].address, Some(address));
    let book = window.read(|session| (session.book)());
    let entry = book.get(&address).unwrap();
    assert_eq!(entry.label, listed[0].label);
    assert_eq!(entry.label, "Treasury · ML-DSA-44");
    assert_eq!(entry.wallet_id, None);
    assert_eq!(SchemeId::MlDsa44.show_key(&key), address.to_string());

    // Its Vector wallet added: the key stays, and so does its wallet.
    let vector = SeedKind::Vector {
        scheme: SchemeId::MlDsa44,
    };
    let more = open_kind(&mut window, seed, 0, vector, "Vector")
        .await
        .unwrap();
    assert_eq!(more.len(), 1);
    let refused = window.read(|session| session.remove_key(seed, 0, SchemeId::MlDsa44));
    assert!(refused.is_err());
    assert_eq!(view(&window).summaries.len(), 2);

    // The Vector wallet gone, removing the key removes its wallet.
    window
        .read(|session| session.remove_wallet(more[0]))
        .unwrap();
    window
        .read(|session| session.remove_key(seed, 0, SchemeId::MlDsa44))
        .unwrap();
    assert!(view(&window).summaries.is_empty());
    assert!(window
        .read(|session| session.seed_sub(seed, 0))
        .unwrap()
        .key(SchemeId::MlDsa44)
        .is_none());
}

#[tokio::test]
async fn a_vector_wallet_is_made_away_from_the_window_with_its_key() {
    let (mut window, seed) = with_account();
    let xmss = SeedKind::Vector {
        scheme: wallet_core::vector::SchemeId::Xmss,
    };
    let added = open_kind(&mut window, seed, 0, xmss, "Treasury · XMSS")
        .await
        .unwrap();
    assert_eq!(added.len(), 1);
    let zero = window.read(|session| session.seed_sub(seed, 0)).unwrap();
    assert!(zero.key(wallet_core::vector::SchemeId::Xmss).is_some());
    let summary = view(&window)
        .summaries
        .iter()
        .find(|wallet| wallet.id == added[0])
        .cloned()
        .unwrap();
    assert_eq!(summary.seed_kind, Some(xmss));
    let book = window.read(|session| (session.book)());
    let entry = book.get(&summary.address.unwrap()).unwrap();
    assert_eq!(entry.origin, Origin::Derived);
    assert_eq!(entry.wallet_id, None);
}

/// The keys of number 0 of the account of [`PHRASE`], as a device holding
/// its Key and Signer shows them.
async fn shared_from_another_device() -> wallet_core::protocol::SeedKeys {
    let (mut other, seed) = with_account();
    open_kind(&mut other, seed, 0, SeedKind::Key, "Treasury · Ed25519")
        .await
        .unwrap();
    open_kind(&mut other, seed, 0, SeedKind::Signer, "Treasury · Signer")
        .await
        .unwrap();
    other
        .read(|session| session.seed_keys(seed, 0))
        .unwrap()
        .unwrap()
}

async fn add_seed_keys(
    window: &mut Window,
    keys: &wallet_core::protocol::SeedKeys,
    labels: &[&str],
) -> Result<Vec<WalletId>, EnrollError> {
    let session = window.session;
    let keys = keys.clone();
    let labels = labels.iter().map(|label| label.to_string()).collect();
    window
        .run(async move { session.add_seed_keys(keys, labels, None).await })
        .await
}

#[tokio::test]
async fn an_account_whose_phrase_is_elsewhere_arrives_named_and_stays_grouped_while_locked() {
    let shared = shared_from_another_device().await;
    assert_eq!(shared.label, "Treasury");
    assert_eq!(shared.sub, 0);
    assert_eq!(shared.keys.len(), 2);

    let mut window = Window::new();
    window.kit.core.create_vault("pw").unwrap();
    // A sub-account with nothing on this device yet shows nothing.
    assert!(window
        .read(|session| session.seed_keys(SeedId::new(), 0))
        .unwrap()
        .is_err());

    let added = add_seed_keys(&mut window, &shared, &["Key here", "Signer here"])
        .await
        .unwrap();
    assert_eq!(added.len(), 2);

    let open = view(&window);
    assert_eq!(open.seeds.len(), 1);
    let account = open.seeds[0].clone();
    assert_eq!(account.label, "Treasury");
    assert_eq!(account.mark.0, shared.mark);
    assert!(!open.seeds_held.contains(&account.id));
    let of = |view: &WalletsView, id: WalletId| {
        view.summaries
            .iter()
            .find(|wallet| wallet.id == id)
            .cloned()
            .unwrap()
    };
    let key = of(&open, added[0]);
    let signer = of(&open, added[1]);
    assert_eq!(key.seed_kind, Some(SeedKind::Key));
    assert_eq!(signer.seed_kind, Some(SeedKind::Signer));
    for wallet in [&key, &signer] {
        assert_eq!(wallet.source.as_ref().unwrap().seed, account.id);
        assert_eq!(wallet.source.as_ref().unwrap().sub, 0);
    }

    // The book names both: the Key as an offline wallet, the Signer as an
    // address, as one key from another device is named.
    let book = window.read(|session| (session.book)());
    let key_entry = book.get(&key.address.unwrap()).unwrap();
    assert_eq!(key_entry.label, "Key here");
    assert_eq!(key_entry.origin, Origin::Imported);
    let signer_entry = book.get(&signer.address.unwrap()).unwrap();
    assert_eq!(signer_entry.label, "Signer here");

    // The same keys again change nothing.
    let again = add_seed_keys(&mut window, &shared, &["Other", "Other"])
        .await
        .unwrap();
    assert_eq!(again, added);
    let after = view(&window);
    assert_eq!(after.seeds, open.seeds);
    assert_eq!(after.summaries, open.summaries);
    let book = window.read(|session| (session.book)());
    assert_eq!(book.get(&key.address.unwrap()).unwrap().label, "Key here");

    // The keys of this device's account at number 0 are those that arrived.
    let back = window
        .read(|session| session.seed_keys(account.id, 0))
        .unwrap()
        .unwrap();
    assert_eq!(back.mark, shared.mark);
    assert_eq!(
        back.keys.iter().map(|key| &key.key).collect::<Vec<_>>(),
        shared.keys.iter().map(|key| &key.key).collect::<Vec<_>>()
    );

    window.session.lock();
    assert_eq!(window.state(), VaultState::Locked);
    let locked = view(&window);
    assert_eq!(locked.seeds, open.seeds);
    assert_eq!(locked.summaries, open.summaries);
    // Public keys only, so the copy kept while locked shows the same.
    let locked_keys = window
        .read(|session| session.seed_keys(account.id, 0))
        .unwrap()
        .unwrap();
    assert_eq!(locked_keys, back);
    // Nothing is added while locked.
    let tried = add_seed_keys(&mut window, &shared, &["Key", "Signer"]).await;
    assert!(matches!(tried, Err(EnrollError::Locked)));
}

#[tokio::test]
async fn keys_that_arrive_where_the_phrase_is_are_made_from_it() {
    let shared = shared_from_another_device().await;
    let (mut window, seed) = with_account();
    let added = add_seed_keys(&mut window, &shared, &["Key", "Signer"])
        .await
        .unwrap();
    let open = view(&window);
    assert_eq!(open.seeds.len(), 1);
    assert!(open.seeds_held.contains(&seed));
    let key = open
        .summaries
        .iter()
        .find(|wallet| wallet.id == added[0])
        .unwrap();
    assert_eq!(key.source.as_ref().unwrap().seed, seed);
    // Its key is here, made from the phrase: the book ties it to the wallet.
    let book = window.read(|session| (session.book)());
    let entry = book.get(&key.address.unwrap()).unwrap();
    assert_eq!(entry.origin, Origin::Derived);
    assert_eq!(entry.wallet_id, Some(added[0]));
}

#[tokio::test]
async fn keys_that_cannot_be_added_change_nothing() {
    let shared = shared_from_another_device().await;
    let mut window = Window::new();
    window.kit.core.create_vault("pw").unwrap();
    let refused = add_seed_keys(&mut window, &shared, &["Key", ""]).await;
    assert!(refused.is_err());
    let after = view(&window);
    assert!(after.seeds.is_empty());
    assert!(after.summaries.is_empty());
}

#[tokio::test]
async fn a_sub_account_is_added_named_and_removed_when_empty() {
    let (mut window, seed) = with_account();
    for (sub, name) in [(1, Some("Payroll")), (2, None), (3, Some(" "))] {
        let session = window.session;
        let name = name.map(str::to_string);
        window
            .run(async move { session.add_sub(seed, sub, name).await })
            .await
            .unwrap();
    }
    let account = view(&window).seeds[0].clone();
    assert_eq!(account.sub(1).unwrap().label.as_deref(), Some("Payroll"));
    assert_eq!(account.sub(2).unwrap().label, None);
    assert_eq!(account.sub(3).unwrap().label, None);

    // One with a wallet stays, and says why.
    open_kind(&mut window, seed, 3, SeedKind::Key, "Three")
        .await
        .unwrap();
    assert_eq!(
        window.read(|session| session.sub_removable(seed, 3)),
        Err("Remove its wallet first: only an empty sub-account is removed.".into())
    );
    assert!(window.read(|session| session.remove_sub(seed, 3)).is_err());

    assert_eq!(
        window.read(|session| session.sub_removable(seed, 2)),
        Ok(())
    );
    window.read(|session| session.remove_sub(seed, 2)).unwrap();
    // The lowest free number is the one added next.
    assert_eq!(window.read(|session| session.next_sub(seed)), Some(2));
    let numbers: Vec<u32> = view(&window).seeds[0]
        .subs
        .iter()
        .map(|open| open.index)
        .collect();
    assert_eq!(numbers, [0, 1, 3]);
}

#[tokio::test]
async fn the_picker_lists_the_wallets_offered_and_the_one_acting_locked_or_not() {
    let (mut window, seed) = with_account();
    let key = open_kind(&mut window, seed, 0, SeedKind::Key, "Key")
        .await
        .unwrap()[0];
    let signer = open_kind(&mut window, seed, 0, SeedKind::Signer, "Signer")
        .await
        .unwrap()[0];
    window.read(|session| session.select_wallet(key)).unwrap();
    let listed = |window: &Window| {
        let offer = window.read(|session| session.picker_wallets());
        let ids: Vec<WalletId> = offer.listed.iter().map(|wallet| wallet.id).collect();
        (ids, offer.none_offered)
    };
    assert_eq!(listed(&window), (vec![key, signer], false));

    window
        .read(|session| session.set_wallet_offered(signer, false))
        .unwrap();
    assert_eq!(listed(&window), (vec![key], false));
    // The wallet acting stays listed, and acting, once it is turned off.
    window
        .read(|session| session.set_wallet_offered(key, false))
        .unwrap();
    assert_eq!(window.read(|session| session.selected_wallet()), Some(key));
    assert_eq!(listed(&window), (vec![key], true));

    // The copy kept while locked says the same.
    window.session.lock();
    assert_eq!(listed(&window), (vec![key], true));

    // Once another wallet is picked, the one before is gone from the list.
    window
        .read(|session| session.select_wallet(signer))
        .unwrap();
    assert_eq!(listed(&window), (vec![signer], true));
}

#[tokio::test]
async fn the_refill_tick_of_a_fee_payer_is_saved_and_read_back() {
    let (mut window, seed) = with_account();
    let key = open_kind(&mut window, seed, 0, SeedKind::Key, "Treasury · Ed25519")
        .await
        .unwrap()[0];
    let signer = open_kind(&mut window, seed, 0, SeedKind::Signer, "Treasury · Signer")
        .await
        .unwrap()[0];
    let refills = |window: &Window, id: WalletId| {
        view(window)
            .summaries
            .iter()
            .find(|wallet| wallet.id == id)
            .unwrap()
            .refill_fees
    };
    assert!(!refills(&window, key));
    window
        .read(|session| session.set_refill_fees(key, true))
        .unwrap();
    assert!(refills(&window, key));
    // Written to the vault, and to the list kept while it is locked: it is
    // there while locked and once the vault is opened again.
    window.session.lock();
    assert!(refills(&window, key));
    window.kit.core.unlock("pw").unwrap();
    assert!(refills(&window, key));
    // A programmatic signer cannot pay fees, so it takes no tick.
    window
        .read(|session| session.set_refill_fees(signer, true))
        .unwrap();
    assert!(!refills(&window, signer));
    window
        .read(|session| session.set_refill_fees(key, false))
        .unwrap();
    assert!(!refills(&window, key));
}

#[tokio::test]
async fn a_rename_reaches_the_names_the_account_gave_its_wallets() {
    let (mut window, seed) = with_account();
    let key = open_kind(&mut window, seed, 0, SeedKind::Key, "Treasury · Ed25519")
        .await
        .unwrap()[0];
    let signer = open_kind(
        &mut window,
        seed,
        0,
        SeedKind::Signer,
        "Treasury · Programmatic signer",
    )
    .await
    .unwrap()[0];
    let sub_key = open_kind(&mut window, seed, 1, SeedKind::Key, "Treasury 1 · Ed25519")
        .await
        .unwrap()[0];
    let typed = open_kind(&mut window, seed, 2, SeedKind::Key, "Savings")
        .await
        .unwrap()[0];
    let summary = |window: &Window, id: WalletId| {
        view(window)
            .summaries
            .iter()
            .find(|wallet| wallet.id == id)
            .cloned()
            .unwrap()
    };
    let address = |window: &Window, id| summary(window, id).address.unwrap();
    // The signer's entry renamed in the book by itself, and a contact named
    // as the Key is.
    let contact = Pubkey::new_unique();
    let signer_at = address(&window, signer);
    window
        .read(|session| {
            session.mutate_workspace(|ws| {
                ws.book.set_label(&signer_at, "Payroll bot");
                ws.book.insert_contact(contact, "Treasury · Ed25519");
            })
        })
        .unwrap();

    window
        .read(|session| session.rename_seed(seed, "Ops"))
        .unwrap();
    window
        .read(|session| session.set_sub_label(seed, 1, Some("Payroll")))
        .unwrap();

    // The vault, as every screen reads it.
    let labels =
        |window: &Window| [key, signer, sub_key, typed].map(|id| summary(window, id).label);
    let renamed = [
        "Ops · Ed25519",
        "Ops · Programmatic signer",
        "Payroll of Ops · Ed25519",
        "Savings",
    ];
    assert_eq!(labels(&window), renamed);
    assert_eq!(summary(&window, sub_key).summary, "Payroll of Ops");

    // The address book follows where it still read the old name.
    let book = window.read(|session| (session.book)());
    let entry = |id| book.get(&address(&window, id)).unwrap().label.clone();
    assert_eq!(entry(key), "Ops · Ed25519");
    assert_eq!(entry(sub_key), "Payroll of Ops · Ed25519");
    assert_eq!(entry(signer), "Payroll bot");
    assert_eq!(book.get(&contact).unwrap().label, "Treasury · Ed25519");

    // What names an address, what a site is told, and the picker.
    let directory = wallet_core::Directory::new(
        &view(&window).summaries,
        book.clone(),
        Arc::new(wallet_core::Holdings::default()),
    );
    let key_at = address(&window, key);
    assert_eq!(
        directory.describe(&key_at).label.as_deref(),
        Some("Ops · Ed25519")
    );
    let shared = window.read(|session| session.shareable_accounts());
    let told = shared
        .iter()
        .find(|account| account.pubkey == key_at)
        .unwrap();
    assert_eq!(told.label, "Ops · Ed25519");
    let picker = window.read(|session| session.picker_wallets());
    let picked = picker
        .listed
        .iter()
        .find(|wallet| wallet.id == sub_key)
        .unwrap();
    assert_eq!(
        (picked.label.as_str(), picked.summary.as_str()),
        ("Payroll of Ops · Ed25519", "Payroll of Ops")
    );

    // Kept while locked, once unlocked, and after a restart.
    window.session.lock();
    assert_eq!(labels(&window), renamed);
    window.kit.core.unlock("pw").unwrap();
    assert_eq!(labels(&window), renamed);
    let restarted = kit_on(window.kit.storage.clone());
    let wallets = restarted.core.slices().wallets.get();
    let after = |id| {
        wallets
            .summaries
            .iter()
            .find(|wallet| wallet.id == id)
            .unwrap()
            .label
            .clone()
    };
    assert_eq!([key, signer, sub_key, typed].map(after), renamed);
    let book_after = restarted
        .core
        .with_workspace(|ws| ws.book.get(&key_at).unwrap().label.clone());
    assert_eq!(book_after, "Ops · Ed25519");
}

#[tokio::test]
async fn a_rename_that_reaches_no_wallet_writes_the_vault_alone() {
    use app_core::storage::WORKSPACE_FILE;
    let (mut window, seed) = with_account();
    let typed = open_kind(&mut window, seed, 0, SeedKind::Key, "Savings")
        .await
        .unwrap()[0];
    let book_writes = window.kit.storage.writes(WORKSPACE_FILE);
    // Adding the wallet named it in the address book.
    assert!(book_writes > 0);

    window
        .read(|session| session.rename_seed(seed, "Ops"))
        .unwrap();
    assert_eq!(view(&window).seeds[0].label, "Ops");
    let kept = view(&window)
        .summaries
        .iter()
        .find(|wallet| wallet.id == typed)
        .unwrap()
        .label
        .clone();
    assert_eq!(kept, "Savings");
    assert_eq!(window.kit.storage.writes(WORKSPACE_FILE), book_writes);
}

/// A wallet as Airlock 0.6.1 kept it: its address made with the passphrase
/// `"pass "`, and `"pass"` stored.
async fn with_a_wrong_key() -> (Window, WalletId, Pubkey) {
    let mut window = Window::new();
    let session = window.session;
    window.kit.core.create_vault("pw").unwrap();
    let signers = spaced("Spaced");
    let address = signers[0].pubkey;
    window.read(|session| session.add_signers(signers)).unwrap();
    let id = view(&window).summaries[0].id;
    window
        .read(|session| {
            session.update_wallet(id, |kind| {
                if let WalletKind::Seed { passphrase, .. } = kind {
                    passphrase.as_mut().unwrap().0 = "pass".into();
                }
            })
        })
        .unwrap();
    session.lock();
    window
        .run(async move { session.unlock(zeroize::Zeroizing::new("pw".into())).await })
        .await
        .unwrap();
    (window, id, address)
}

fn spaced(label: &str) -> Vec<NewSigner> {
    let made = wallet_core::derive_batch(PHRASE, "pass ", "m/44'/501'/0'/0'", 0, 1).unwrap();
    NewSigner::from_seed_accounts(label, PHRASE, "pass ", &made)
}

#[tokio::test]
async fn a_wallet_whose_passphrase_lost_its_spaces_is_kept_and_never_offered() {
    let (window, id, address) = with_a_wrong_key().await;
    let marked = view(&window).summaries[0].clone();
    assert!(marked.wrong_key);
    assert_eq!((marked.id, marked.address), (id, Some(address)));
    window.read(|session| {
        assert!(session.cannot_receive(&address));
        assert!(session.shareable_accounts().is_empty());
        assert!(session.picker_wallets().none_offered);
        assert!(session.route_of(id).is_err());
        assert!(session.sign_site_message(address, b"hello").is_err());
        assert!(crate::actions::wallets::member_candidates(&[marked]).is_empty());
    });

    // Added again with the passphrase as it is, it works, and removing the
    // old one leaves the new one its address in the book.
    window
        .read(|session| session.add_signers(spaced("Again")))
        .unwrap();
    window.read(|session| {
        assert!(!session.cannot_receive(&address));
        assert!(session.sign_site_message(address, b"hello").is_ok());
        let again = session.wallet_at(&address).unwrap();
        assert_eq!(again.label, "Again");
        session.remove_wallet(id).unwrap();
        let entry = (session.book)().get(&address).unwrap().clone();
        assert_eq!(entry.wallet_id, Some(again.id));
    });
}

#[tokio::test]
async fn a_locked_vault_refuses_every_change_and_the_book_follows() {
    let window = Window::new();
    window.kit.core.create_vault("pw").unwrap();
    let signers = spaced("Savings");
    let address = signers[0].pubkey;
    window.read(|session| session.add_signers(signers)).unwrap();
    let id = view(&window).summaries[0].id;
    window.read(|session| session.lock());

    window.read(|session| {
        let refused = [
            session.rename_wallet(id, "Other".into()),
            session.set_wallet_offered(id, false),
            session.set_refill_fees(id, true),
            session.update_wallet(id, |kind| kind.set_fee_payer(None)),
            session.remove_wallet(id),
        ];
        for tried in refused {
            assert!(matches!(tried, Err(VaultError::Locked)), "{tried:?}");
        }
        let entry = (session.book)().get(&address).unwrap().clone();
        assert_eq!(
            (entry.wallet_id, entry.label.as_str()),
            (Some(id), "Savings")
        );
    });
    assert_eq!(view(&window).summaries[0].label, "Savings");
}
