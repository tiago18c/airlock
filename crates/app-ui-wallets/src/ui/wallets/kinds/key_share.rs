//! Wallets moved to another device by their public keys: exporting one or
//! several as QR codes or text, and adding what another device exported.
//! The wallets of one number of an account go together, as one account's
//! keys, so the other device groups them under the same account.

use super::*;
use crate::ui::transfer::receive::QrScanner;
use crate::ui::transfer::send::PayloadShare;
use crate::ui::{ActionSheet, Glyph, Icon, PaneMenu};
use wallet_core::protocol::{
    decode_object, decode_payload, encode_seed_keys, encode_wallet_keys, parse_payload_text,
    QrObject, SeedKeys, WalletKey,
};
use wallet_core::shared_keys::{
    arriving, exportable, lone_key_of, seed_kind_of, Arrival, KeyToAdd,
};
use wallet_core::vector::SchemeId;
use wallet_core::{default_label, key_kinds, SeedId, SeedKind, SeedMark, SeedRecord};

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

/// What Copy public key says for a pointer resting on it, on a key's own
/// line and in the menu of the wallet that is an account's ML-DSA-44 key.
pub(in crate::ui) const COPY_KEY_TITLE: &str =
    "Copy the whole public key, in hex: what a Vector wallet's \"A key held elsewhere\" takes";

/// The end of a wallet card's buttons: its dialogs and its less used actions.
///
/// On a wider screen, the Details and Settings icon buttons where `dialogs`
/// (see [`WalletDialogButtons`]), then a three-dot menu with Rename, Export
/// public key, when another device can add the wallet by its key, Copy
/// public key, for the wallet that is an account's ML-DSA-44 key, Make
/// default, for a wallet of an account that is not its number's default,
/// and Remove.
///
/// On a phone a menu under the button would cover the card it acts on, and
/// five buttons do not fit one row. The three dots open a bottom sheet
/// instead, titled with the wallet's name, that lists Details and Settings
/// too: one place for each, and the card keeps only what starts something.
///
/// On a wallet's line of an account's card, a phone's width moves Details
/// and Settings into the three-dot menu on a wider build too, as the
/// sheet has them: the line keeps its chips, balance and buttons on one
/// line.
///
/// The dialogs live here, not in the menu or the sheet, so they outlast it.
/// The sheet is an [`ActionSheet`], as the pane's menu is on a phone. The
/// three dots sit at the end of the card's name line, drawn without a box,
/// as the copy button beside the address is: the card's boxed buttons are
/// the ones that start something.
#[component]
pub(in crate::ui) fn WalletRowMenu(
    wallet: WalletSummary,
    /// The wallet has Details where it is a smart contract wallet: every
    /// wallet but a hot key. Every wallet has Settings, a hot key's holding
    /// only whether it is offered and whether the fees it pays are refilled.
    dialogs: bool,
    /// The whole public key of the account's ML-DSA-44 key this wallet is,
    /// which Copy public key copies in hex, as a key's own line does.
    #[props(default)]
    public_key: Option<Vec<u8>>,
    /// Why the wallet is not removed yet, which disables Remove and is its
    /// tip: an account's ML-DSA-44 key whose Vector wallet is here.
    #[props(default)]
    remove_blocked: Option<String>,
    on_remove: EventHandler<()>,
) -> Element {
    let session = use_context::<Session>();
    let hex_key = public_key.map(hex::encode);
    let copy_key = move |hex_key: String| {
        move |_| {
            let _ = app_ui_kit::platform::copy_text(&hex_key);
        }
    };
    let remove_title = remove_blocked
        .clone()
        .unwrap_or_else(|| "Remove this wallet from this device".to_string());
    let remove_disabled = remove_blocked.is_some();
    // A hot key's Settings hold its refill tick (D29), which every wallet
    // that can pay fees has.
    let dialogs = dialogs || wallet.class == WalletClass::Hot;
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
    let view = (session.wallets)();
    let make_default = may_make_default(&wallet, &view.summaries, &view.seeds);
    let default_title = make_default.as_ref().map(|choice| choice.title.clone());
    let target = make_default.map(|choice| (choice.seed, choice.sub, choice.kind));
    let choose_default = move |_| {
        let Some((seed, sub, kind)) = target else {
            return;
        };
        session.when_unlocked(
            "Unlock the vault to choose the default wallet.",
            move || {
                // Only a locked vault refuses it, and a save that failed is
                // shown by the session.
                let _ = session.set_key_default(seed, sub, kind);
            },
        );
    };
    let settings_title = settings_title(&wallet);
    rsx! {
        NotOfferedNote { wallet: wallet.clone() }
        if phone {
            button { class: "ghost icon-btn sm wallet-more",
                title: "More actions",
                aria_label: "More actions",
                aria_haspopup: "dialog",
                onclick: move |_| sheet_open.set(true),
                Icon { glyph: Glyph::More }
            }
        } else {
            WalletDialogButtons { wallet: wallet.clone() }
            PaneMenu { label: "More actions", glyph: Glyph::More, small: true,
                // Drawn only on a wallet's line of an account's card at a
                // phone's width, where its Details and Settings buttons
                // leave the line for its menu (`.narrow-item` in main.css).
                if has_details {
                    button { class: "pane-menu-item narrow-item",
                        role: "menuitem",
                        title: "Details: its addresses, members and how it is set up",
                        aria_label: "Details of {label}",
                        aria_haspopup: "dialog",
                        onclick: move |_| details_open.set(true),
                        Icon { glyph: Glyph::Info }
                        "Details"
                    }
                }
                button { class: "pane-menu-item narrow-item",
                    role: "menuitem",
                    title: settings_title,
                    aria_label: "Settings of {label}",
                    aria_haspopup: "dialog",
                    onclick: move |_| settings_open.set(true),
                    Icon { glyph: Glyph::Gear }
                    "Settings"
                }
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
                if let Some(hex_key) = hex_key.clone() {
                    button { class: "pane-menu-item",
                        role: "menuitem",
                        title: COPY_KEY_TITLE,
                        onclick: copy_key(hex_key),
                        Icon { glyph: Glyph::Copy }
                        "Copy public key"
                    }
                }
                if let Some(title) = default_title.clone() {
                    button { class: "pane-menu-item",
                        role: "menuitem",
                        title,
                        onclick: choose_default,
                        Icon { glyph: Glyph::Check }
                        "Make default"
                    }
                }
                button { class: "pane-menu-item danger",
                    role: "menuitem",
                    disabled: remove_disabled,
                    title: remove_title.clone(),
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
            button { class: "more-item",
                title: settings_title,
                aria_label: "Settings of {label}",
                aria_haspopup: "dialog",
                onclick: move |_| settings_open.set(true),
                Icon { glyph: Glyph::Gear }
                span { "Settings" }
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
            if let Some(hex_key) = hex_key {
                button { class: "more-item",
                    title: COPY_KEY_TITLE,
                    onclick: copy_key(hex_key),
                    Icon { glyph: Glyph::Copy }
                    span { "Copy public key" }
                }
            }
            if let Some(title) = default_title {
                button { class: "more-item",
                    title,
                    onclick: choose_default,
                    Icon { glyph: Glyph::Check }
                    span { "Make default" }
                }
            }
            button { class: "more-item danger",
                disabled: remove_disabled,
                title: remove_title,
                onclick: move |_| on_remove.call(()),
                Icon { glyph: Glyph::Trash }
                span { "Remove" }
            }
        }
        crate::ui::wallets::RenameWalletModal { open: rename_open, id, label: label.clone() }
        WalletDialogs { wallet, settings_open, details_open }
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

/// A wallet of an account that may be made the default of its key: the
/// wallet its key's row shows first (D27).
#[derive(Clone, Debug, PartialEq)]
struct KeyDefaultChoice {
    seed: SeedId,
    sub: u32,
    kind: SeedKind,
    /// What "Make default" says of it, for a pointer resting on it.
    title: String,
}

/// Where `wallet` may be made the default of its key: a wallet of a number
/// of an account, whose key has another wallet here, and that is not its
/// key's default already. `None` otherwise: a wallet of no account, at a
/// path of its own, or alone in its row.
fn may_make_default(
    wallet: &WalletSummary,
    wallets: &[WalletSummary],
    seeds: &[SeedRecord],
) -> Option<KeyDefaultChoice> {
    let kind = wallet.seed_kind?;
    let source = wallet.source.as_ref()?;
    let account = seeds.iter().find(|seed| seed.id == source.seed)?;
    let sub = source.number()?;
    let number = account.sub(sub)?;
    let here: Vec<SeedKind> = wallets
        .iter()
        .filter(|other| {
            other
                .source
                .as_ref()
                .is_some_and(|other| other.is_at(source.seed, sub))
        })
        .filter_map(|other| other.seed_kind)
        .collect();
    let scheme = kind.key_scheme();
    let in_row = key_kinds(scheme)
        .into_iter()
        .filter(|kind| here.contains(kind))
        .count();
    if in_row < 2 || number.key_default(scheme, &here) == Some(kind) {
        return None;
    }
    let mut title = format!(
        "Make this the default of its {} key: the wallet its row shows first",
        scheme.label()
    );
    if number
        .number_default(&here)
        .is_some_and(|now| now.key_scheme() == scheme)
    {
        let name =
            crate::ui::wallets::seeds::number_name(&account.label, sub, number.label.as_deref());
        title.push_str(&format!(
            ", and so the default wallet of {name}: the one that acts, and whose address is given, when it is chosen"
        ));
    }
    Some(KeyDefaultChoice {
        seed: source.seed,
        sub,
        kind,
        title,
    })
}

/// One key of an account's, as a dialog lists it: its kind, where its
/// funds are, and what adding it here would do.
#[derive(Clone, Debug, PartialEq)]
struct AccountKeyRow {
    /// "Ed25519", "Signer", "Vector · Falcon-512", or for a key with no
    /// wallet "Falcon-512 key".
    kind: String,
    address: Option<Pubkey>,
    /// A post-quantum key that arrived with no wallet and has no address,
    /// shown by the SHA-256 of its public key. An ML-DSA-44 key is shown by
    /// `address`, the one it signs for itself.
    hash: Option<String>,
    /// A key that arrived with no wallet: it takes no label.
    lone: bool,
    /// What is said of a key that arrived with no wallet.
    note: String,
    arrival: Arrival,
    /// The label it is offered under.
    label: String,
}

/// An account's keys that arrived from another device, read against this
/// device.
#[derive(Clone, Debug, PartialEq)]
struct AccountArrival {
    /// The account here with the same mark: its label, and whether this
    /// device holds its recovery phrase.
    here: Option<(String, bool)>,
    keys: Vec<AccountKeyRow>,
}

/// Read `keys` against the wallets and accounts here. Each key is offered
/// under the label a wallet of its kind is offered under when added from
/// the account here, or from the label that arrived when it is new.
fn read_account(
    keys: &SeedKeys,
    wallets: &[WalletSummary],
    seeds: &[SeedRecord],
    held: &[SeedId],
) -> AccountArrival {
    let here = seeds
        .iter()
        .find(|seed| seed.mark == SeedMark(keys.mark))
        .map(|seed| (seed.label.clone(), held.contains(&seed.id)));
    let holds_seed = here.as_ref().is_some_and(|(_, held)| *held);
    let account_label = here
        .as_ref()
        .map(|(label, _)| label.clone())
        .unwrap_or_else(|| keys.label.clone());
    let open_here = seeds
        .iter()
        .find(|seed| seed.mark == SeedMark(keys.mark))
        .and_then(|seed| seed.sub(keys.sub));
    let read = arriving(wallets, &keys.keys);
    let rows = keys
        .keys
        .iter()
        .zip(read)
        .map(|(key, read)| {
            if let Some(scheme) = lone_key_of(key) {
                return match scheme {
                    Ok(scheme) => {
                        let here = match scheme {
                            SchemeId::Ed25519 => open_here.is_some(),
                            SchemeId::MlDsa44
                            | SchemeId::Falcon512
                            | SchemeId::Xmss
                            | SchemeId::Mayo2 => {
                                open_here.and_then(|open| open.key(scheme)).is_some()
                            }
                        };
                        // An ML-DSA-44 key is named by the address it
                        // signs for itself, never by its hash.
                        let own = scheme.key_address(&key.key);
                        AccountKeyRow {
                            kind: format!("{} key", scheme.label()),
                            address: match scheme {
                                SchemeId::Ed25519 => Pubkey::try_from(key.key.as_slice()).ok(),
                                SchemeId::MlDsa44
                                | SchemeId::Falcon512
                                | SchemeId::Xmss
                                | SchemeId::Mayo2 => own,
                            },
                            hash: (scheme != SchemeId::Ed25519 && own.is_none())
                                .then(|| scheme.show_key(&key.key)),
                            lone: true,
                            note: lone_key_note(own.is_some(), holds_seed).into(),
                            arrival: if here {
                                Arrival::AlreadyHere {
                                    label: format!("a key of {account_label}"),
                                }
                            } else {
                                Arrival::New
                            },
                            label: key.label.clone(),
                        }
                    }
                    Err(err) => AccountKeyRow {
                        kind: read.becomes,
                        address: None,
                        hash: None,
                        lone: true,
                        note: lone_key_note(false, holds_seed).into(),
                        arrival: Arrival::Refused(err.to_string()),
                        label: key.label.clone(),
                    },
                };
            }
            match seed_kind_of(key) {
                Ok(kind) => AccountKeyRow {
                    kind: kind.label(),
                    address: read.address,
                    hash: None,
                    lone: false,
                    note: String::new(),
                    arrival: read.arrival,
                    label: default_label(
                        &account_label,
                        keys.sub,
                        open_here.and_then(|open| open.label.as_deref()),
                        kind,
                    ),
                },
                Err(err) => AccountKeyRow {
                    kind: read.becomes,
                    address: read.address,
                    hash: None,
                    lone: false,
                    note: String::new(),
                    arrival: Arrival::Refused(err.to_string()),
                    label: key.label.clone(),
                },
            }
        })
        .collect();
    AccountArrival { here, keys: rows }
}

/// What is said of a key that arrived with no wallet. One with an address
/// of its own (`own`: an ML-DSA-44 key) is that address's wallet, which a
/// device that holds the account's recovery phrase (`holds_seed`) makes
/// from it, and any other device adds with its key elsewhere.
fn lone_key_note(own: bool, holds_seed: bool) -> &'static str {
    match (own, holds_seed) {
        (true, true) => "A key of the account, at the address it signs for itself. Its wallet is made here from the recovery phrase. Nothing is made on chain.",
        (true, false) => "A key of the account, at the address it signs for itself. Its wallet is added here with its key on the other device, which signs what this one builds for it. Nothing is made on chain.",
        (false, _) => "A key of the account, with no wallet. Nothing is made on chain.",
    }
}

/// Number `sub` of the account `seed` as one account's keys: a QR code and
/// text, with what is in it listed. `name` is the account's or the
/// sub-account's, as its menu shows it.
#[component]
pub(in crate::ui) fn SeedKeysExportModal(
    seed: SeedId,
    sub: u32,
    name: String,
    on_close: EventHandler<()>,
) -> Element {
    let session = use_context::<Session>();
    let shown: Result<(SeedKeys, QrObject), String> = match session.seed_keys(seed, sub) {
        None => Err("Unlock the vault to show its public keys.".into()),
        Some(Err(err)) => Err(err.to_string()),
        // As the code carries it: labels cut to what fits.
        Some(Ok(keys)) => encode_seed_keys(&keys)
            .and_then(|bytes| decode_object(&bytes))
            .map(|object| (keys, object))
            .map_err(|err| err.to_string()),
    };
    let listed = shown.as_ref().ok().map(|(keys, _)| {
        let read = arriving(&[], &keys.keys);
        keys.keys
            .iter()
            .zip(read)
            .map(|(key, read)| {
                let kind = seed_kind_of(key)
                    .map(|kind| kind.label())
                    .unwrap_or(read.becomes);
                // A key that goes with no wallet: an ML-DSA-44 key by the
                // address it signs for itself, as its wallet's line shows
                // it, and any other by the SHA-256 of its public key.
                let lone = lone_key_of(key).and_then(Result::ok);
                let own = lone.and_then(|scheme| scheme.key_address(&key.key));
                let hash = match lone {
                    Some(_) if own.is_some() => None,
                    Some(SchemeId::Ed25519) => Pubkey::try_from(key.key.as_slice())
                        .ok()
                        .map(|key| key.to_string()),
                    Some(scheme) => Some(scheme.show_key(&key.key)),
                    None => None,
                };
                (kind, read.address.or(own), hash)
            })
            .collect::<Vec<_>>()
    });
    let lede = match sub {
        0 => "On the other device, open Wallets, Add wallet, From another device, and scan this or paste the text. It adds these wallets under the same account.",
        _ => "On the other device, open Wallets, Add wallet, From another device, and scan this or paste the text. It adds these wallets under the same sub-account.",
    };

    rsx! {
        div { class: "modal-backdrop", onclick: move |_| on_close.call(()),
            div { class: "modal", onclick: move |evt| evt.stop_propagation(),
                div { class: "stack",
                    h3 { "Export public keys of {name}" }
                    p { class: "lede wordy", "{lede}" }
                    if let Some(listed) = listed {
                        p { class: "note",
                            "Only public keys are in it. The recovery phrase and every secret key stay on this device."
                        }
                        ul { class: "derive-list",
                            for (at, (kind, address, hash)) in listed.into_iter().enumerate() {
                                li { class: "derive-row", key: "{at}",
                                    div { class: "stack",
                                        p { "{kind}" }
                                        if let Some(address) = address {
                                            AddressRow { pubkey: address }
                                        }
                                        if let Some(hash) = hash {
                                            code { class: "mono key-hash-text muted", "{hash}" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    match shown {
                        Ok((_, object)) => rsx! {
                            PayloadShare { objects: vec![object],
                                button { class: "ghost", onclick: move |_| on_close.call(()), "Close" }
                            }
                        },
                        Err(err) => rsx! {
                            p { class: "error", "{err}" }
                            div { class: "btn-row",
                                button { class: "ghost", onclick: move |_| on_close.call(()), "Close" }
                            }
                        },
                    }
                }
            }
        }
    }
}

/// What a payload from another device carries for the form to list.
#[derive(Clone, Debug, PartialEq)]
enum ReadKeys {
    /// Wallet keys, from one object or several.
    Wallets(Vec<WalletKey>),
    /// The keys of one number of an account, which come on their own.
    Account(SeedKeys),
}

/// What the form takes from `objects`, or why it takes none of them.
fn read_objects(objects: Vec<QrObject>) -> Result<ReadKeys, String> {
    let mut keys = Vec::new();
    let mut account = None;
    let count = objects.len();
    for object in objects {
        match object {
            QrObject::WalletKeys(more) => keys.extend(more),
            QrObject::SeedKeys(seed) => {
                if count > 1 {
                    return Err(
                        "An account's keys come on their own. Read them apart from anything else."
                            .into(),
                    );
                }
                account = Some(seed);
            }
            QrObject::Transaction(_)
            | QrObject::Signature(_)
            | QrObject::Context(_)
            | QrObject::PublicKey { .. }
            | QrObject::KeyRotation(_)
            | QrObject::AccountState(_)
            | QrObject::MoveProof(_) => {
                return Err(
                    "That is not an export of wallet keys. On the other device, use Export public key on a wallet, Export public keys on an account, or Export public keys on Wallets."
                        .into(),
                );
            }
        }
    }
    match account {
        Some(seed) => Ok(ReadKeys::Account(seed)),
        None => Ok(ReadKeys::Wallets(keys)),
    }
}

/// One key read from another device, as the form holds it.
#[derive(Clone, PartialEq)]
struct ImportRow {
    key: WalletKey,
    label: String,
    checked: bool,
}

/// An account's keys read from another device, with the label typed for
/// each.
#[derive(Clone, PartialEq)]
struct AccountImport {
    keys: SeedKeys,
    labels: Vec<String>,
}

/// Add-wallet form: wallets another device exported by their public keys.
/// Takes one object or several, pasted or scanned, and lists every key. An
/// account's keys come on their own, and are listed under the account.
#[component]
pub fn KeyImportForm(on_done: EventHandler<()>) -> Element {
    let session = use_context::<Session>();
    let view = (session.wallets)();
    let wallets = view.summaries.clone();
    let payer_wallets = payers(
        &wallets,
        crate::state::use_network().is_none(),
        &session.cluster(),
    );
    let mut rows = use_signal(Vec::<ImportRow>::new);
    let mut account = use_signal(|| None::<AccountImport>);
    let mut pasted = use_signal(String::new);
    let mut scanning = use_signal(|| false);
    let mut fee_payer = use_signal(|| None::<WalletId>);
    let mut error = use_signal(|| None::<String>);
    let mut adding = use_signal(|| false);

    let keys: Vec<WalletKey> = rows().iter().map(|row| row.key.clone()).collect();
    let seen = arriving(&wallets, &keys);
    let account_read = account().map(|import| {
        (
            read_account(&import.keys, &wallets, &view.seeds, &view.seeds_held),
            import,
        )
    });

    // Keys already listed are not listed again. A key new here starts ticked.
    let mut take = move |objects: Vec<QrObject>| {
        let arrived = match read_objects(objects) {
            Ok(ReadKeys::Wallets(keys)) => {
                if account.peek().is_some() {
                    error.set(Some(
                        "An account's keys are listed. Add them, or Cancel, before reading other keys."
                            .into(),
                    ));
                    return;
                }
                keys
            }
            Ok(ReadKeys::Account(keys)) => {
                if !rows.peek().is_empty() {
                    error.set(Some(
                        "Wallets are listed. Add them, or Cancel, before reading an account's keys."
                            .into(),
                    ));
                    return;
                }
                error.set(None);
                let here = (session.wallets)();
                let read = read_account(&keys, &here.summaries, &here.seeds, &here.seeds_held);
                let labels = read.keys.into_iter().map(|row| row.label).collect();
                account.set(Some(AccountImport { keys, labels }));
                return;
            }
            Err(err) => {
                error.set(Some(err));
                return;
            }
        };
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

    // The keys of an account go in together. Where this device holds its
    // recovery phrase, a wallet not here yet is made from it, away from the
    // window: a post-quantum key takes a few seconds.
    let save_account = move |_| {
        let Some(import) = account() else {
            return;
        };
        error.set(None);
        adding.set(true);
        let payer = fee_payer();
        crate::actions::spawn_app_task(async move {
            let added = session
                .add_seed_keys(import.keys, import.labels, payer)
                .await;
            // The form may be gone by now: then nothing is kept.
            if let Ok(mut adding) = adding.try_write() {
                *adding = false;
            }
            match added {
                Ok(_) => {
                    crate::actions::network::start_refresh(session);
                    on_done.call(());
                }
                Err(err) => {
                    if let Ok(mut error) = error.try_write() {
                        *error = Some(crate::actions::sentence(err));
                    }
                }
            }
        });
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
        if let Some((read, import)) = account_read.clone() {
            AccountKeysList { read, import, account, busy: adding() }
            WalletPicker {
                label: "Pays fees",
                options: payer_wallets.clone(),
                selected: fee_payer(),
                none_label: "Choose a hot wallet",
                on_change: move |id| fee_payer.set(id),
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
            button { class: "ghost", disabled: adding(), onclick: move |_| on_done.call(()), "Cancel" }
            if let Some((read, _)) = account_read {
                button { class: "primary",
                    disabled: adding() || read.keys.iter().all(|row| row.arrival != Arrival::New),
                    aria_busy: adding(),
                    onclick: save_account,
                    if adding() { "Adding…" } else { "Add to this device" }
                }
            } else {
                button { class: "primary",
                    disabled: seen.is_empty(),
                    onclick: save,
                    "Add selected"
                }
            }
        }
    }
}

/// An account's keys as the form lists them: the account and the number,
/// whether the account is here already, then each key with its kind, its
/// address and a label.
#[component]
fn AccountKeysList(
    read: AccountArrival,
    import: AccountImport,
    account: Signal<Option<AccountImport>>,
    busy: bool,
) -> Element {
    let mut account = account;
    let sub = import.keys.sub;
    let label = import.keys.label.clone();
    let held = read.here.as_ref().is_some_and(|(_, held)| *held);
    let status = match &read.here {
        Some((here, true)) => format!(
            "This account is here as {here}, with its recovery phrase: a wallet not here yet is made from it."
        ),
        Some((here, false)) => format!(
            "This account is here as {here}. Its recovery phrase is on another device."
        ),
        None => "A new account on this device. Its recovery phrase stays on the other device, where its wallets are added; their public keys are brought here.".to_string(),
    };
    rsx! {
        div { class: "stack",
            p {
                strong { "{label}" }
                if sub > 0 {
                    span { class: "muted", " · sub-account {sub}" }
                }
            }
            p { class: "note", "{status}" }
            ul { class: "derive-list",
                for (at, row) in read.keys.iter().cloned().enumerate() {
                    li { class: "derive-row", key: "{at}",
                        div { class: "stack",
                            if row.lone {
                                p { "{row.kind}" }
                                p { class: "muted", "{row.note}" }
                                if let Some(hash) = row.hash.clone() {
                                    div { class: "addr-full key-hash",
                                        span { class: "key-hash-label", title: "SHA-256 of its public key", "SHA-256" }
                                        code { class: "mono key-hash-text", "{hash}" }
                                    }
                                }
                            } else {
                            input {
                                r#type: "text",
                                "aria-label": "Label of {row.kind}",
                                disabled: busy || row.arrival != Arrival::New,
                                value: "{import.labels.get(at).cloned().unwrap_or_default()}",
                                oninput: move |evt| {
                                    if let Some(import) = account.write().as_mut() {
                                        if let Some(label) = import.labels.get_mut(at) {
                                            *label = evt.value();
                                        }
                                    }
                                },
                            }
                            p { class: "muted", "{row.kind}" }
                            }
                            if let Some(address) = row.address {
                                AddressRow { pubkey: address }
                            }
                            match row.arrival.clone() {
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
            if busy && held {
                p { class: "muted", "Making its keys from the recovery phrase. This takes a few seconds." }
            } else if busy {
                p { class: "muted", "Adding…" }
            }
        }
    }
}

#[cfg(test)]
#[path = "key_share_tests.rs"]
mod tests;
