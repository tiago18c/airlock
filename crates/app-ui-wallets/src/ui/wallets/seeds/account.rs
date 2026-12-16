//! An account's card: its header with its menu and its +, its wallets at
//! number 0, and each sub-account as a card of its own inside it.

use super::dialogs::{DefaultModal, NameModal, RemoveSeedModal};
use super::init_ask::InitAskModal;
use super::key_row::VectorAskModal;
use super::number::{sub_phrase, sub_title, AddMenu, NumberItems, NumberWork};
use super::other_paths::OtherPathsItem;
use super::sub_dialogs::{AddSubModal, RemoveSubModal};
use super::typed_ask::TypedAskModal;
use super::xmss_ask::XmssAskModal;
use super::*;
use crate::ui::wallets::kinds::SeedKeysExportModal;

/// One account and everything made from it, as one card.
#[component]
pub(in crate::ui) fn AccountEntry(account: AccountView, current: Option<WalletId>) -> Element {
    let session = use_context::<Session>();
    let work = use_context::<SeedWork>();
    let locked = !session.is_unlocked();
    let seed = account.seed.id;
    let label = account.seed.label.clone();
    let held = (session.wallets)().seeds_held.contains(&seed);
    let mut rename_open = use_signal(|| false);
    let mut remove_open = use_signal(|| false);
    let mut default_open = use_signal(|| false);
    let mut export_open = use_signal(|| false);
    let mut add_sub_number = use_signal(|| None::<u32>);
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
        .sum::<usize>()
        + account.other.wallets.len();
    let adding_sub = (work.adding)().get(&(seed, 0)) == Some(&Adding::Sub);
    let asked = (work.asked)().filter(|ask| ask.seed == seed);
    // One dialog at a time: a setup asked about waits for the key's dialog.
    let init = (work.init)().filter(|ask| ask.seed == seed && asked.is_none());
    // Asked before its wallet is added, so never while another is open.
    let xmss = (work.xmss)().filter(|ask| ask.seed == seed);
    let typed = (work.typed)().filter(|ask| ask.seed == seed);
    let error = (work.errors)().get(&(seed, u32::MAX)).cloned();
    let choose_default = own.as_ref().is_some_and(|own| own.default_choices() > 1);

    // The dialog names the number it adds, and adds it with its name.
    let add_sub = move |_| {
        work.set_error((seed, u32::MAX), None);
        add_sub_number.set(session.next_sub(seed));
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
                    aria_haspopup: "dialog",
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

    let fold = fold_key(seed, None);
    let collapsed = is_collapsed(&fold);
    let current_title = account.current_title(current, collapsed);

    rsx! {
        li { class: if collapsed { "seed-entry seed-card collapsed" } else { "seed-entry seed-card" },
            aria_label: "{label}",
            div { class: "seed-head",
                FoldButton { fold, name: label.clone() }
                div { class: "seed-title",
                    h3 { class: "seed-name", "{label}" }
                    if let Some(title) = current_title {
                        CardCurrentChip { title }
                    }
                    if !locked && !held {
                        crate::ui::NoteTip {
                            label: "Its recovery phrase is on another device",
                            text: "Its recovery phrase is on another device. Wallets are added to it there, and their public keys brought here.",
                        }
                    }
                }
                if !locked {
                    div { class: "btn-row wallet-side",
                        if let Some(own) = own.clone() {
                            AddMenu { seed, account_label: label.clone(), number: own, held }
                        }
                        RowMenu { title: label.clone(), items }
                    }
                }
            }
            if adding_sub {
                p { class: "muted seed-note", role: "status", "Adding a sub-account…" }
            }
            if let Some(error) = error {
                p { class: "error seed-note", role: "alert", "{error}" }
            }
            NumberWork { seed, index: 0 }
            ul { class: "tree seed-body",
                if let Some(own) = own.clone() {
                    NumberItems { seed, account_label: label.clone(), number: own, collapsed, held }
                }
                if !collapsed {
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
                    OtherPathsItem { seed, other: account.other.clone(), current }
                }
            }
        }
        NameModal {
            open: rename_open,
            title: "Rename {label}",
            current: label.clone(),
            on_save: rename,
        }
        RemoveSeedModal { open: remove_open, seed, label: label.clone(), wallets, mark: short_mark(&account.seed) }
        AddSubModal { seed, number: add_sub_number }
        if let Some(ask) = asked {
            VectorAskModal { ask }
        }
        if let Some(ask) = init {
            InitAskModal { key: "{ask.wallet}", ask }
        }
        if let Some(ask) = xmss {
            XmssAskModal { ask }
        }
        if let Some(ask) = typed {
            TypedAskModal { ask }
        }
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

/// A sub-account: a card inside its account's, headed by its name, "Payroll",
/// or "Sub-account 2" while it has none (D31), with its wallets inside.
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
    let remove_open = use_signal(|| false);
    let removable = session.sub_removable(seed, index);
    let keys = number.sub.as_ref().map_or(0, |sub| sub.keys.len());
    let choose_default = number.default_choices() > 1;
    let title = sub_title(index, name.as_deref());
    let phrase = sub_phrase(index, name.as_deref());
    // What a screen reader calls the card, and its fold: "Sub-account
    // Payroll", "Sub-account 2".
    let spoken = match &name {
        Some(name) => format!("Sub-account {name}"),
        None => title.clone(),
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
            {remove_sub_item(class, role, removable.clone(), remove_open)}
        }
    };
    let fold = fold_key(seed, Some(index));
    let collapsed = is_collapsed(&fold);
    let current_title = number.current_title(current);
    rsx! {
        li { class: if collapsed { "seed-sub seed-card collapsed" } else { "seed-sub seed-card" },
            aria_label: "{spoken}",
            div { class: "seed-sub-head",
                FoldButton { fold, name: phrase.clone() }
                div { class: "seed-title",
                    span { class: "seed-sub-name", "{title}" }
                    if let Some(title) = current_title {
                        CardCurrentChip { title }
                    }
                }
                // An open number has a sub-account record to name.
                if !locked {
                    div { class: "btn-row wallet-side",
                        AddMenu { seed, account_label: account_label.clone(), number: number.clone(), held }
                        if number.sub.is_some() {
                            RowMenu { title: title.clone(), items }
                        }
                    }
                }
            }
            NumberWork { seed, index }
            ul { class: "tree seed-body",
                NumberItems { seed, account_label: account_label.clone(), number: number.clone(), collapsed, held }
            }
        }
        NameModal {
            open: name_open,
            title: if name.is_some() { format!("Rename {phrase}") } else { format!("Name {phrase}") },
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
        RemoveSubModal { open: remove_open, seed, index, name: phrase.clone(), keys }
        DefaultModal { open: default_open, seed, name: phrase, number }
    }
}

/// "Remove" in a sub-account's menu, last and in the danger style. Shown
/// disabled, its title saying why, when `wallet-core` says it is not
/// removable.
fn remove_sub_item(
    class: &'static str,
    role: Option<&'static str>,
    removable: Result<(), String>,
    mut open: Signal<bool>,
) -> Element {
    let title = match &removable {
        Ok(()) => "Remove this empty sub-account from this device".to_string(),
        Err(why) => why.clone(),
    };
    rsx! {
        button { class: "{class} danger",
            role,
            aria_haspopup: "dialog",
            title: "{title}",
            disabled: removable.is_err(),
            onclick: move |_| open.set(true),
            Icon { glyph: Glyph::Trash }
            span { "Remove" }
        }
    }
}
