use super::*;
use crate::book::workspace::Workspace;
use crate::fixtures::pk;
use crate::keys::signer::KeypairSigner;
use crate::wallets::roster::shareable_accounts;

/// A hot wallet named `label`, offered.
fn hot(label: &str) -> WalletRecord {
    WalletRecord::from_keypair_seed(label, KeypairSigner::new_random().seed_bytes())
}

fn not_offered(mut wallet: WalletRecord) -> WalletRecord {
    wallet.offered = false;
    wallet
}

fn labels<T>(listed: &[T], label: impl Fn(&T) -> &str) -> Vec<String> {
    listed.iter().map(|one| label(one).to_string()).collect()
}

#[test]
fn a_new_wallet_is_offered() {
    assert!(hot("A").offered);
    assert!(WalletRecord::offline("B", pk(1)).offered);
    let mut data = VaultData::default();
    let id = data.add_offline_wallet("C", pk(2), None).unwrap();
    assert!(data.wallets.iter().find(|w| w.id == id).unwrap().offered);
}

#[test]
fn a_list_offers_the_wallets_offered_and_those_it_keeps_in_their_order() {
    let all = vec![
        hot("A"),
        not_offered(hot("B")),
        hot("C"),
        not_offered(hot("D")),
    ];
    let shown = offer(&all, |_| false);
    assert_eq!(labels(&shown.listed, |w| &w.label), ["A", "C"]);
    assert!(!shown.none_offered);

    let kept = offer(&all, |w| w.label == "D");
    assert_eq!(labels(&kept.listed, |w| &w.label), ["A", "C", "D"]);
}

#[test]
fn with_no_wallet_offered_the_list_says_so_and_holds_only_what_it_keeps() {
    let all = vec![not_offered(hot("A")), not_offered(hot("B"))];
    let none = offer(&all, |_| false);
    assert!(none.listed.is_empty());
    assert!(none.none_offered);

    let kept = offer(&all, |w| w.label == "B");
    assert_eq!(labels(&kept.listed, |w| &w.label), ["B"]);
    assert!(kept.none_offered);

    // No wallet at all is not "none offered": there is nothing to turn on.
    let empty: Vec<WalletRecord> = Vec::new();
    assert!(!offer(&empty, |_| true).none_offered);
}

#[test]
fn a_wallet_picked_by_itself_is_the_first_offered_or_the_first_of_all() {
    let all = vec![not_offered(hot("A")), hot("B"), hot("C")];
    assert_eq!(first_offered(&all).unwrap().label, "B");
    let none = vec![not_offered(hot("A")), not_offered(hot("B"))];
    assert_eq!(first_offered(&none).unwrap().label, "A");
    assert!(first_offered::<WalletRecord>(&[]).is_none());
}

#[test]
fn the_app_acts_first_as_a_wallet_offered() {
    let mut data = VaultData::default();
    let (a, b, c) = (not_offered(hot("A")), hot("B"), hot("C"));
    let (a_id, b_id, c_id) = (a.id, b.id, c.id);
    data.wallets = vec![a, b, c];
    // Nothing chosen, as after the first unlock: the first offered.
    assert_eq!(data.acting_wallet(), Some(b_id));

    // The wallet chosen acts, offered or not.
    data.selected = Some(a_id);
    assert_eq!(data.acting_wallet(), Some(a_id));

    // Once the wallet acting is removed, the first one offered takes over.
    data.selected = Some(b_id);
    data.remove_wallet(b_id);
    assert_eq!(data.acting_wallet(), Some(c_id));

    // With none offered, the first of all.
    data.set_offered(c_id, false);
    assert_eq!(data.acting_wallet(), Some(a_id));
}

#[test]
fn turning_a_wallet_off_does_not_change_the_wallet_the_app_acts_as() {
    let mut data = VaultData::default();
    let (a, b) = (hot("A"), hot("B"));
    let (a_id, b_id) = (a.id, b.id);
    data.wallets = vec![a, b];
    data.selected = Some(b_id);
    assert!(data.set_offered(b_id, false));
    assert_eq!(data.selected, Some(b_id));
    assert_eq!(data.acting_wallet(), Some(b_id));
    assert!(!data.wallets[1].offered);
    assert!(data.wallets[0].offered);

    // Nor when nothing was chosen and the first wallet is turned off: the
    // choice stays empty, and only what acts by itself moves on.
    data.selected = None;
    data.set_offered(b_id, true);
    data.set_offered(a_id, false);
    assert_eq!(data.selected, None);
    assert_eq!(data.acting_wallet(), Some(b_id));

    assert!(!data.set_offered(WalletId::new(), false));
}

#[test]
fn the_picker_keeps_the_wallet_acting_until_another_is_picked() {
    let mut data = VaultData::default();
    let (a, b, c) = (hot("A"), hot("B"), hot("C"));
    let (a_id, b_id) = (a.id, b.id);
    data.wallets = vec![a, b, c];
    data.selected = Some(b_id);
    data.set_offered(b_id, false);
    let summaries = data.summaries();
    let acting = data.acting_wallet();
    let picker = offer(&summaries, |w| Some(w.id) == acting);
    assert_eq!(labels(&picker.listed, |w| &w.label), ["A", "B", "C"]);

    data.selected = Some(a_id);
    let acting = data.acting_wallet();
    let picker = offer(&data.summaries(), |w| Some(w.id) == acting);
    assert_eq!(labels(&picker.listed, |w| &w.label), ["A", "C"]);
}

#[test]
fn a_connect_request_lists_the_wallets_offered_and_what_the_site_was_given() {
    let mut data = VaultData::default();
    let (a, b, c) = (hot("A"), hot("B"), not_offered(hot("C")));
    let given = c.address().unwrap();
    data.wallets = vec![a, not_offered(b), c];
    let shareable = shareable_accounts(Some(&data), &Workspace::default());
    // Every wallet can still be shared: a site that holds one keeps it.
    assert_eq!(shareable.len(), 3);
    assert_eq!(
        shareable.iter().map(|one| one.offered).collect::<Vec<_>>(),
        [true, false, false]
    );

    let new_site = offer(&shareable, |_| false);
    assert_eq!(labels(&new_site.listed, |one| &one.label), ["A"]);
    let site_given_c = offer(&shareable, |one| one.pubkey == given);
    assert_eq!(labels(&site_given_c.listed, |one| &one.label), ["A", "C"]);
}

#[test]
fn a_record_from_before_reads_as_offered_and_an_offered_one_writes_nothing() {
    let wallet = hot("A");
    let text = serde_json::to_string(&wallet).unwrap();
    assert!(!text.contains("offered"), "{text}");
    let back: WalletRecord = serde_json::from_str(&text).unwrap();
    assert!(back.offered);

    let off = not_offered(wallet);
    let text = serde_json::to_string(&off).unwrap();
    assert!(text.contains(r#""offered":false"#), "{text}");
    let back: WalletRecord = serde_json::from_str(&text).unwrap();
    assert!(!back.offered);
}

#[test]
fn the_setting_survives_the_vault_saved_and_read_again_and_the_copy_without_secrets() {
    let data = VaultData {
        wallets: vec![hot("A"), not_offered(hot("B"))],
        ..VaultData::default()
    };
    // A backup is the vault's own document, written and read whole.
    let back: VaultData = serde_json::from_str(&serde_json::to_string(&data).unwrap()).unwrap();
    assert_eq!(
        back.wallets.iter().map(|w| w.offered).collect::<Vec<_>>(),
        [true, false]
    );
    // The copy kept while locked lists the same wallets in the picker.
    let copy = data.without_secrets();
    assert_eq!(
        copy.wallets.iter().map(|w| w.offered).collect::<Vec<_>>(),
        [true, false]
    );
    assert_eq!(
        copy.summaries()
            .iter()
            .map(|w| w.offered)
            .collect::<Vec<_>>(),
        [true, false]
    );
}

#[test]
fn a_key_shared_with_another_device_arrives_offered_there() {
    use crate::wallets::shared_keys::exportable;
    let mut here = VaultData::default();
    let off = not_offered(hot("A"));
    let address = off.address().unwrap();
    here.wallets = vec![off];
    // What is exported is the key, its role and its label: no setting.
    let shared = exportable(&here.summaries());
    assert_eq!(shared.len(), 1);
    let qr_protocol::WalletKey {
        role: _,
        label: _,
        key,
    } = &shared[0].key;
    assert_eq!(key.as_slice(), address.as_ref());
    // The other device makes its own record, offered until it says not.
    let mut there = VaultData::default();
    let id = there.add_offline_wallet("A", address, None).unwrap();
    assert!(there.wallets.iter().find(|w| w.id == id).unwrap().offered);
}
