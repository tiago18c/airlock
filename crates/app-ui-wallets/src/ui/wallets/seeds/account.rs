//! An account's entry: its row with its menu, its wallets at number 0, and
//! each sub-account nested under it.

use super::dialogs::{DefaultModal, NameModal, RemoveSeedModal};
use super::number::NumberItems;
use super::*;
use crate::ui::wallets::kinds::SeedKeysExportModal;

/// One account and everything made from it.
#[component]
pub(in crate::ui) fn AccountEntry(account: AccountView, current: Option<WalletId>) -> Element {
    let session = use_context::<Session>();
    let work = use_context::<SeedWork>();
    let locked = !session.is_unlocked();
    let seed = account.seed.id;
    let label = account.seed.label.clone();
    let held = (session.wallets)().seeds_held.contains(&seed);
    let mark = short_mark(&account.seed);
    let mut rename_open = use_signal(|| false);
    let mut remove_open = use_signal(|| false);
    let mut default_open = use_signal(|| false);
    let mut export_open = use_signal(|| false);
    let own = account
        .numbers
        .iter()
        .find(|number| number.index == 0)
        .cloned();
    let subs: Vec<NumberView> = account
        .numbers
        .iter()
        .filter(|number| number.index > 0)
        .cloned()
        .collect();
    let wallets = account
        .numbers
        .iter()
        .map(|number| number.kinds.len() + number.paths.len())
        .sum::<usize>();
    let adding_sub = (work.adding)().get(&(seed, 0)) == Some(&None);
    let error = (work.errors)().get(&(seed, u32::MAX)).cloned();
    let choose_default = own.as_ref().is_some_and(|own| own.kinds.len() > 1);

    let add_sub = move |_| {
        let Some(next) = session.next_sub(seed) else {
            return;
        };
        let at = (seed, u32::MAX);
        work.set_error(at, None);
        work.set_adding((seed, 0), Some(None));
        crate::actions::spawn_app_task(async move {
            let opened = session.open_sub(seed, next, session.vector_offered()).await;
            work.set_adding((seed, 0), None);
            if let Err(err) = opened {
                work.set_error(at, Some(crate::actions::sentence(err)));
            }
        });
    };
    let rename = move |name: String| {
        session
            .rename_seed(seed, &name)
            .map_err(|err| err.to_string())
    };

    // Nothing in the menu works without the vault, so it is not offered
    // while the vault is locked.
    let items = move |(class, role): (&'static str, Option<&'static str>)| {
        rsx! {
            button { class,
                role,
                aria_haspopup: "dialog",
                onclick: move |_| rename_open.set(true),
                Icon { glyph: Glyph::Pencil }
                span { "Rename" }
            }
            if held {
                button { class,
                    role,
                    title: "Add the next sub-account: another set of keys made from the same recovery phrase",
                    disabled: adding_sub,
                    onclick: add_sub,
                    Icon { glyph: Glyph::Plus }
                    span { "Add sub-account" }
                }
            }
            if choose_default {
                button { class,
                    role,
                    aria_haspopup: "dialog",
                    title: "Choose the wallet that acts when this account is chosen",
                    onclick: move |_| default_open.set(true),
                    Icon { glyph: Glyph::Check }
                    span { "Make default" }
                }
            }
            button { class,
                role,
                aria_haspopup: "dialog",
                title: "Show this account's public keys, for another device to add its wallets under the same account",
                onclick: move |_| export_open.set(true),
                Icon { glyph: Glyph::Export }
                span { "Export public keys" }
            }
            button { class: "{class} danger",
                role,
                aria_haspopup: "dialog",
                title: "Remove this account from this device",
                onclick: move |_| remove_open.set(true),
                Icon { glyph: Glyph::Trash }
                span { "Remove" }
            }
        }
    };

    rsx! {
        li { class: "seed-entry",
            div { class: "seed-head",
                div { class: "seed-title",
                    h3 { class: "seed-name", "{label}" }
                    span { class: "chip kind", "seed" }
                    code { class: "seed-mark",
                        title: "What names this account's recovery phrase. The same words typed in again show the same.",
                        "{mark}"
                    }
                }
                if !locked {
                    div { class: "btn-row wallet-side",
                        RowMenu { title: label.clone(), items }
                    }
                }
            }
            if !locked && !held {
                p { class: "note seed-note", "Its recovery phrase is on another device. Wallets are added to it there, and their public keys brought here." }
            }
            if adding_sub {
                p { class: "muted seed-note", "Adding a sub-account…" }
            }
            if let Some(error) = error {
                p { class: "error seed-note", "{error}" }
            }
            ul { class: "tree seed-nest",
                if let Some(own) = own.clone() {
                    NumberItems { seed, account_label: label.clone(), number: own, held, current }
                }
                for number in subs {
                    SubAccountItem {
                        key: "{number.index}",
                        seed,
                        account_label: label.clone(),
                        number,
                        held,
                        current,
                    }
                }
            }
        }
        NameModal {
            open: rename_open,
            title: "Rename {label}",
            current: label.clone(),
            on_save: rename,
        }
        RemoveSeedModal { open: remove_open, seed, label: label.clone(), wallets }
        if export_open() {
            SeedKeysExportModal {
                seed,
                sub: 0,
                name: label.clone(),
                on_close: move |_| export_open.set(false),
            }
        }
        if let Some(own) = own {
            DefaultModal { open: default_open, seed, name: label.clone(), number: own }
        }
    }
}

/// A sub-account: its row, "1 · Payroll", then its wallets nested once more.
#[component]
fn SubAccountItem(
    seed: SeedId,
    account_label: String,
    number: NumberView,
    held: bool,
    current: Option<WalletId>,
) -> Element {
    let session = use_context::<Session>();
    let locked = !session.is_unlocked();
    let index = number.index;
    let name = number.sub.as_ref().and_then(|sub| sub.label.clone());
    let mut name_open = use_signal(|| false);
    let mut default_open = use_signal(|| false);
    let mut export_open = use_signal(|| false);
    let choose_default = number.kinds.len() > 1;
    let title = match &name {
        Some(name) => format!("{index} · {name}"),
        None => format!("{index} · Sub-account"),
    };
    let set_name = move |name: String| {
        let name = Some(name.as_str()).filter(|name| !name.is_empty());
        session
            .set_sub_label(seed, index, name)
            .map_err(|err| err.to_string())
    };
    let items = move |(class, role): (&'static str, Option<&'static str>)| {
        rsx! {
            button { class,
                role,
                aria_haspopup: "dialog",
                onclick: move |_| name_open.set(true),
                Icon { glyph: Glyph::Pencil }
                span { "Name" }
            }
            if choose_default {
                button { class,
                    role,
                    aria_haspopup: "dialog",
                    title: "Choose the wallet that acts when this sub-account is chosen",
                    onclick: move |_| default_open.set(true),
                    Icon { glyph: Glyph::Check }
                    span { "Make default" }
                }
            }
            button { class,
                role,
                aria_haspopup: "dialog",
                title: "Show this sub-account's public keys, for another device to add its wallets under the same sub-account",
                onclick: move |_| export_open.set(true),
                Icon { glyph: Glyph::Export }
                span { "Export public keys" }
            }
        }
    };
    rsx! {
        li { class: "seed-sub",
            div { class: "seed-sub-head",
                span { class: "seed-sub-name",
                    span { class: "seed-num", "{index}" }
                    span { " · " }
                    if let Some(name) = name.clone() {
                        span { "{name}" }
                    } else {
                        span { class: "muted", "Sub-account" }
                    }
                }
                // An open number has a sub-account record to name.
                if !locked && number.sub.is_some() {
                    div { class: "btn-row wallet-side",
                        RowMenu { title: title.clone(), items }
                    }
                }
            }
            ul { class: "tree seed-nest",
                NumberItems { seed, account_label: account_label.clone(), number: number.clone(), held, current }
            }
        }
        NameModal {
            open: name_open,
            title: "Name sub-account {index}",
            current: name.unwrap_or_default(),
            may_clear: true,
            on_save: set_name,
        }
        if export_open() {
            SeedKeysExportModal {
                seed,
                sub: index,
                name: format!("{account_label} · {title}"),
                on_close: move |_| export_open.set(false),
            }
        }
        DefaultModal { open: default_open, seed, name: title, number }
    }
}
