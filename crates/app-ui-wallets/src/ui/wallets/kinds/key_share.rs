//! Wallets moved to another device by their public keys: exporting one or
//! several as QR codes or text, and adding what another device exported.

use super::*;
use crate::ui::transfer::receive::QrScanner;
use crate::ui::transfer::send::PayloadShare;
use crate::ui::{ActionSheet, Glyph, Icon, PaneMenu};
use wallet_core::protocol::{
    decode_payload, encode_wallet_keys, parse_payload_text, QrObject, WalletKey,
};
use wallet_core::shared_keys::{arriving, exportable, Arrival, KeyToAdd};

/// The keys of `keys` as one or more wallet keys objects, each a QR
/// carousel and text. More than one when they do not fit in one transfer.
#[component]
pub(in crate::ui) fn KeyExportModal(keys: Vec<WalletKey>, on_close: EventHandler<()>) -> Element {
    let parts = use_memo(use_reactive!(|(keys)| {
        encode_wallet_keys(&keys).map_err(|err| err.to_string())
    }));
    let mut at = use_signal(|| 0usize);
    let (all, failed) = match parts() {
        Ok(all) => (all, None),
        Err(err) => (Vec::new(), Some(err)),
    };
    let count = all.len();
    let shown = at().min(count.saturating_sub(1));
    let part = all.get(shown).cloned();
    let many = keys.len() > 1;

    rsx! {
        div { class: "modal-backdrop", onclick: move |_| on_close.call(()),
            div { class: "modal", onclick: move |evt| evt.stop_propagation(),
                div { class: "stack",
                    h3 { if many { "Export {keys.len()} public keys" } else { "Export public key" } }
                    p { class: "lede wordy",
                        "No secret leaves this device. On the online device, open Wallets, Add wallet, From another device, and scan this or paste the text. A Vector wallet is initialized from there."
                    }
                    if count > 1 {
                        div { class: "segmented", role: "group", aria_label: "Part",
                            for part in 0..count {
                                button {
                                    key: "{part}",
                                    class: if part == shown { "tab on" } else { "tab" },
                                    onclick: move |_| at.set(part),
                                    "Part {part + 1} of {count}"
                                }
                            }
                        }
                        p { class: "hint", "The keys do not fit in one transfer. Scan every part." }
                    }
                    if let Some(err) = failed {
                        p { class: "error", "{err}" }
                    }
                    if let Some(part) = part {
                        PayloadShare { objects: vec![part],
                            button { class: "ghost", onclick: move |_| on_close.call(()), "Close" }
                        }
                    } else {
                        div { class: "btn-row",
                            button { class: "ghost", onclick: move |_| on_close.call(()), "Close" }
                        }
                    }
                }
            }
        }
    }
}

/// The end of a wallet card's buttons: its dialogs and its less used actions.
///
/// On a wider screen, the Details and Settings icon buttons where `dialogs`
/// (see [`WalletDialogButtons`]), then a three-dot menu with Rename, Export
/// public key, when another device can add the wallet by its key, and Remove.
///
/// On a phone a menu under the button would cover the card it acts on, and
/// five buttons do not fit one row. The three dots open a bottom sheet
/// instead, titled with the wallet's name, that lists Details and Settings
/// too: one place for each, and the card keeps only what starts something.
///
/// The dialogs live here, not in the menu or the sheet, so they outlast it.
/// The sheet is an [`ActionSheet`], as the pane's menu is on a phone. The
/// three dots sit at the end of the card's name line, drawn without a box,
/// as the copy button beside the address is: the card's boxed buttons are
/// the ones that start something.
#[component]
pub(in crate::ui) fn WalletRowMenu(
    wallet: WalletSummary,
    /// The wallet has Settings, and Details where it is a smart contract
    /// wallet: every wallet but a hot key.
    dialogs: bool,
    on_remove: EventHandler<()>,
) -> Element {
    let session = use_context::<Session>();
    let phone = app_ui_kit::ui::use_phone_layout();
    let mut export_open = use_signal(|| false);
    let mut sheet_open = use_signal(|| false);
    let mut settings_open = use_signal(|| false);
    let mut details_open = use_signal(|| false);
    let mut rename_open = use_signal(|| false);
    // The name is kept in the vault.
    let rename = move |_| {
        session.when_unlocked("Unlock the vault to rename a wallet.", move || {
            rename_open.set(true)
        });
    };
    let id = wallet.id;
    let label = wallet.label.clone();
    let has_details = dialogs && wallet.contract.is_some();
    let found = exportable(&(session.wallets)().summaries)
        .into_iter()
        .find(|one| one.id == id);
    let export_title = found.as_ref().map(|found| {
        format!(
            "Show this wallet's public key, for another device to add it as {}",
            found.becomes
        )
    });
    rsx! {
        if phone {
            button { class: "ghost icon-btn sm wallet-more",
                title: "More actions",
                aria_label: "More actions",
                aria_haspopup: "dialog",
                onclick: move |_| sheet_open.set(true),
                Icon { glyph: Glyph::More }
            }
        } else {
            if dialogs {
                WalletDialogButtons { wallet: wallet.clone() }
            }
            PaneMenu { label: "More actions", glyph: Glyph::More, small: true,
                button { class: "pane-menu-item",
                    role: "menuitem",
                    aria_haspopup: "dialog",
                    onclick: rename,
                    Icon { glyph: Glyph::Pencil }
                    "Rename"
                }
                if let Some(title) = export_title.clone() {
                    button { class: "pane-menu-item",
                        role: "menuitem",
                        title,
                        onclick: move |_| export_open.set(true),
                        Icon { glyph: Glyph::Export }
                        "Export public key"
                    }
                }
                button { class: "pane-menu-item danger",
                    role: "menuitem",
                    title: "Remove this wallet from this device",
                    onclick: move |_| on_remove.call(()),
                    Icon { glyph: Glyph::Trash }
                    "Remove"
                }
            }
        }
        ActionSheet { open: sheet_open, title: label.clone(), label: "Actions of {label}",
            if has_details {
                button { class: "more-item",
                    title: "Details: its addresses, members and how it is set up",
                    aria_label: "Details of {label}",
                    aria_haspopup: "dialog",
                    onclick: move |_| details_open.set(true),
                    Icon { glyph: Glyph::Info }
                    span { "Details" }
                }
            }
            if dialogs {
                button { class: "more-item",
                    title: "Settings: who pays its fees, and how it signs",
                    aria_label: "Settings of {label}",
                    aria_haspopup: "dialog",
                    onclick: move |_| settings_open.set(true),
                    Icon { glyph: Glyph::Gear }
                    span { "Settings" }
                }
            }
            button { class: "more-item",
                aria_haspopup: "dialog",
                onclick: rename,
                Icon { glyph: Glyph::Pencil }
                span { "Rename" }
            }
            if let Some(title) = export_title {
                button { class: "more-item",
                    title,
                    onclick: move |_| export_open.set(true),
                    Icon { glyph: Glyph::Export }
                    span { "Export public key" }
                }
            }
            button { class: "more-item danger",
                title: "Remove this wallet from this device",
                onclick: move |_| on_remove.call(()),
                Icon { glyph: Glyph::Trash }
                span { "Remove" }
            }
        }
        crate::ui::wallets::RenameWalletModal { open: rename_open, id, label: label.clone() }
        if dialogs {
            WalletDialogs { wallet, settings_open, details_open }
        }
        if export_open() {
            if let Some(found) = found {
                KeyExportModal { keys: vec![found.key.clone()], on_close: move |_| export_open.set(false) }
            }
        }
    }
}

/// Pick wallets of this device and export their public keys together.
#[component]
pub fn ExportKeysModal(on_close: EventHandler<()>) -> Element {
    let session = use_context::<Session>();
    let wallets = (session.wallets)().summaries.clone();
    let options = exportable(&wallets);
    let mut picked = use_signal(|| options.iter().map(|one| one.id).collect::<Vec<_>>());
    let mut showing = use_signal(|| false);
    let chosen: Vec<WalletKey> = options
        .iter()
        .filter(|one| picked().contains(&one.id))
        .map(|one| one.key.clone())
        .collect();

    if showing() && !chosen.is_empty() {
        return rsx! {
            KeyExportModal { keys: chosen, on_close: move |_| on_close.call(()) }
        };
    }
    rsx! {
        div { class: "modal-backdrop", onclick: move |_| on_close.call(()),
            div { class: "modal", onclick: move |evt| evt.stop_propagation(),
                div { class: "stack",
                    h3 { "Export public keys" }
                    p { class: "lede wordy",
                        "Another device adds each key as an offline wallet, a Vector wallet or programmatic signer whose key is kept here, or the same multisig."
                    }
                    if options.is_empty() {
                        p { class: "note", "No wallet here can be added elsewhere by its key." }
                    }
                    ul { class: "derive-list",
                        for one in options.clone() {
                            li { class: "derive-row", key: "{one.id}",
                                input {
                                    r#type: "checkbox",
                                    "aria-label": "{one.key.label}",
                                    checked: picked().contains(&one.id),
                                    onchange: move |_| {
                                        let mut next = picked();
                                        match next.iter().position(|id| *id == one.id) {
                                            Some(at) => {
                                                next.remove(at);
                                            }
                                            None => next.push(one.id),
                                        }
                                        picked.set(next);
                                    },
                                }
                                div {
                                    p { "{one.key.label}" }
                                    p { class: "muted", "{one.becomes}" }
                                }
                            }
                        }
                    }
                    div { class: "btn-row",
                        button { class: "ghost", onclick: move |_| on_close.call(()), "Cancel" }
                        button { class: "primary",
                            disabled: chosen.is_empty(),
                            onclick: move |_| showing.set(true),
                            "Show {chosen.len()} key(s)"
                        }
                    }
                }
            }
        }
    }
}

/// One key read from another device, as the form holds it.
#[derive(Clone, PartialEq)]
struct ImportRow {
    key: WalletKey,
    label: String,
    checked: bool,
}

/// Add-wallet form: wallets another device exported by their public keys.
/// Takes one object or several, pasted or scanned, and lists every key.
#[component]
pub fn KeyImportForm(on_done: EventHandler<()>) -> Element {
    let session = use_context::<Session>();
    let wallets = (session.wallets)().summaries.clone();
    let payer_wallets = payers(&wallets, crate::state::use_network().is_none());
    let mut rows = use_signal(Vec::<ImportRow>::new);
    let mut pasted = use_signal(String::new);
    let mut scanning = use_signal(|| false);
    let mut fee_payer = use_signal(|| None::<WalletId>);
    let mut error = use_signal(|| None::<String>);

    let keys: Vec<WalletKey> = rows().iter().map(|row| row.key.clone()).collect();
    let seen = arriving(&wallets, &keys);

    // Keys already listed are not listed again. A key new here starts ticked.
    let mut take = move |objects: Vec<QrObject>| {
        let mut arrived = Vec::new();
        for object in objects {
            let keys = match object {
                QrObject::WalletKeys(keys) => keys,
                QrObject::SeedKeys(_) => {
                    error.set(Some(
                        "That is an export of an account's keys, which this form does not take yet. On the other device, use Export public key on each of its wallets."
                            .into(),
                    ));
                    return;
                }
                QrObject::Transaction(_)
                | QrObject::Signature(_)
                | QrObject::Context(_)
                | QrObject::PublicKey { .. }
                | QrObject::KeyRotation(_)
                | QrObject::AccountState(_) => {
                    error.set(Some(
                        "That is not an export of wallet keys. On the other device, use Export public key on a wallet, or Export public keys on Wallets."
                            .into(),
                    ));
                    return;
                }
            };
            arrived.extend(keys);
        }
        error.set(None);
        let here = (session.wallets)().summaries.clone();
        let mut next = rows();
        for key in arrived {
            if next.iter().any(|row| row.key == key) {
                continue;
            }
            let fresh = arriving(&here, std::slice::from_ref(&key))
                .first()
                .is_some_and(|one| one.arrival == Arrival::New);
            next.push(ImportRow {
                label: key.label.clone(),
                key,
                checked: fresh,
            });
        }
        rows.set(next);
    };

    let save = move |_| {
        error.set(None);
        let listed = rows();
        let read = arriving(
            &(session.wallets)().summaries,
            &listed.iter().map(|row| row.key.clone()).collect::<Vec<_>>(),
        );
        let picks: Vec<KeyToAdd> = listed
            .iter()
            .zip(&read)
            .filter(|(row, one)| row.checked && one.arrival == Arrival::New)
            .map(|(row, _)| KeyToAdd {
                key: row.key.clone(),
                label: row.label.clone(),
            })
            .collect();
        if picks.is_empty() {
            error.set(Some("Tick at least one new wallet.".into()));
            return;
        }
        match session.add_wallet_keys(picks, fee_payer()) {
            Ok(added) => {
                on_done.call(());
                crate::actions::network::start_refresh(session);
                let ids = added
                    .iter()
                    .filter(|one| !one.offline)
                    .map(|one| one.id)
                    .collect();
                crate::actions::spawn_app_task(crate::actions::wallets::read_added_squads(
                    session, ids,
                ));
            }
            Err(err) => error.set(Some(err.to_string())),
        }
    };

    rsx! {
        div { class: "segmented", role: "group", aria_label: "How to load it",
            button {
                class: if scanning() { "tab" } else { "tab on" },
                onclick: move |_| scanning.set(false),
                "Paste"
            }
            button {
                class: if scanning() { "tab on" } else { "tab" },
                onclick: move |_| scanning.set(true),
                "Scan a QR code"
            }
        }
        if scanning() {
            QrScanner {
                on_payload: move |bytes: Vec<u8>| match decode_payload(&bytes) {
                    Ok(objects) => take(objects),
                    Err(err) => error.set(Some(err.to_string())),
                },
            }
        } else {
            label { "Exported keys (JSON)"
                textarea {
                    value: "{pasted}",
                    placeholder: "Paste here…",
                    autocomplete: "off",
                    autocapitalize: "off",
                    autocorrect: "off",
                    spellcheck: "false",
                    oninput: move |evt| pasted.set(evt.value()),
                }
            }
            div { class: "btn-row",
                button {
                    onclick: move |_| match parse_payload_text(&pasted()) {
                        Ok(objects) => {
                            take(objects);
                            pasted.set(String::new());
                        }
                        Err(err) => error.set(Some(err.to_string())),
                    },
                    "Read"
                }
            }
        }
        if !seen.is_empty() {
            ul { class: "derive-list",
                for (at, one) in seen.iter().cloned().enumerate() {
                    li { class: "derive-row", key: "{at}",
                        input {
                            r#type: "checkbox",
                            "aria-label": "Add {one.key.label}",
                            disabled: one.arrival != Arrival::New,
                            checked: one.arrival == Arrival::New && rows().get(at).is_some_and(|row| row.checked),
                            onchange: move |_| {
                                if let Some(row) = rows.write().get_mut(at) {
                                    row.checked = !row.checked;
                                }
                            },
                        }
                        div { class: "stack",
                            input {
                                r#type: "text",
                                "aria-label": "Label",
                                value: "{rows().get(at).map(|row| row.label.clone()).unwrap_or_default()}",
                                oninput: move |evt| {
                                    if let Some(row) = rows.write().get_mut(at) {
                                        row.label = evt.value();
                                    }
                                },
                            }
                            p { class: "muted", "{one.becomes}" }
                            if let Some(address) = one.address {
                                AddressRow { pubkey: address }
                            }
                            match one.arrival.clone() {
                                Arrival::New => rsx! {},
                                Arrival::AlreadyHere { label } => rsx! {
                                    p { class: "muted", "Already here, as {label}." }
                                },
                                Arrival::Refused(why) => rsx! {
                                    p { class: "warn", "{why}" }
                                },
                            }
                        }
                    }
                }
            }
            WalletPicker {
                label: "Pays fees",
                options: payer_wallets.clone(),
                selected: fee_payer(),
                none_label: "Choose a hot wallet",
                on_change: move |id| fee_payer.set(id),
            }
        }
        if let Some(err) = error() {
            p { class: "error", "{err}" }
        }
        div { class: "btn-row",
            button { class: "ghost", onclick: move |_| on_done.call(()), "Cancel" }
            button { class: "primary",
                disabled: seen.is_empty(),
                onclick: save,
                "Add selected"
            }
        }
    }
}
