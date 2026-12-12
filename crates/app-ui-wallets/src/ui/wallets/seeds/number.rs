//! One number of an account: its wallets as compact rows, the + that adds
//! the kinds not added yet with what the chain has where each would be, and
//! what an Add under way or refused says.

use super::*;
use wallet_core::default_label;

/// The rows of one number, as items of its card's list: its kinds' wallets,
/// its wallets at a path of their own, then the signers and Vector wallets
/// of no account its keys control. Collapsed, only the line of its default
/// wallet.
#[component]
pub(in crate::ui) fn NumberItems(number: NumberView, collapsed: bool) -> Element {
    let default = number.default_wallet().map(|wallet| wallet.id);
    if collapsed {
        return match number.collapsed_wallet().cloned() {
            Some(wallet) => rsx! {
                CompactEntry { key: "{wallet.id}", is_default: Some(wallet.id) == default, wallet }
            },
            None => rsx! {},
        };
    }
    rsx! {
        for wallet in number.shown().cloned().collect::<Vec<_>>() {
            CompactEntry { key: "{wallet.id}", is_default: Some(wallet.id) == default, wallet }
        }
    }
}

/// The + on an account's or a sub-account's header: a menu of the kinds its
/// number does not have yet, each with what the chain has where it would
/// be, that adds the one picked. None where nothing is left to add, or
/// nothing can be added here.
#[component]
pub(in crate::ui) fn AddMenu(
    seed: SeedId,
    account_label: String,
    number: NumberView,
    /// This device holds the account's seed, so kinds can be added here.
    held: bool,
) -> Element {
    let session = use_context::<Session>();
    let work = use_context::<SeedWork>();
    let network = crate::state::use_network();
    let phone = crate::ui::use_phone_layout();
    let locked = !session.is_unlocked();
    let to_add = number.to_add(session.vector_offered());
    let index = number.index;
    let open_number = number.sub.is_some();
    let key: NumberKey = (session.network_key(), seed, index);
    let shown = offers_add(&to_add, held, locked);
    let mut open = use_signal(|| false);

    // Read once, when the + is first shown on this network. The answer is
    // kept by the screen, so a card shown again does not read again.
    let first = key.clone();
    use_effect(use_reactive!(|(first, open_number, shown)| {
        if let Some(network) = network.filter(|_| open_number && shown) {
            if !work.statuses.peek().contains_key(&first) {
                work.read(network, first.clone());
            }
        }
    }));

    if !shown {
        return rsx! {};
    }
    let read = (work.statuses)().get(&key).cloned();
    let reading = (work.reading)().contains(&key);
    let adding = (work.adding)().get(&(seed, index)).copied();
    let busy = adding.is_some();
    let name = if index == 0 {
        account_label.clone()
    } else {
        format!("sub-account {index}")
    };
    let label = format!("Add a wallet to {name}");

    let add = Callback::new(move |kind: SeedKind| {
        let label = default_label(&account_label, index, kind);
        let at = (seed, index);
        work.set_error(at, None);
        work.set_adding(at, Some(Some(kind)));
        let key = key.clone();
        crate::actions::spawn_app_task(async move {
            let added = session.open_kind(seed, index, kind, &label).await;
            work.set_adding(at, None);
            match added {
                Ok(_) => {
                    if let Some(network) = network {
                        work.read(network, key);
                    }
                }
                Err(err) => work.set_error(at, Some(crate::actions::sentence(err))),
            }
        });
    });

    let items = move |(class, role): (&'static str, Option<&'static str>)| {
        rsx! {
            for (kind, closed) in to_add.clone() {
                button { class: "{class} add-kind",
                    key: "{kind.label()}",
                    role,
                    disabled: closed || busy,
                    title: if closed {
                        "Closed on chain from this device. Its key is not used again: add one at another sub-account."
                    } else {
                        "Add this wallet, made from the account's recovery phrase"
                    },
                    onclick: move |_| add.call(kind),
                    Icon { glyph: Glyph::Plus }
                    span { class: "add-kind-name", "{kind.label()}" }
                    if closed {
                        span { class: "chip", "closed" }
                    } else {
                        match read.as_ref() {
                            Some(StatusRead::Read(found)) => match status_words(found, kind) {
                                Some((words, care, why)) => rsx! {
                                    span {
                                        class: if care { "chip warn" } else { "add-kind-status" },
                                        title: why,
                                        "{words}"
                                    }
                                },
                                None => rsx! {},
                            },
                            Some(StatusRead::Failed(why)) => rsx! {
                                span { class: "add-kind-status", title: "{why}", "not read" }
                            },
                            None if reading => rsx! {
                                span { class: "add-kind-status", "reading…" }
                            },
                            None => rsx! {},
                        }
                    }
                }
            }
        }
    };

    if phone {
        return rsx! {
            button { class: "icon-btn sm seed-add",
                r#type: "button",
                title: "{label}",
                aria_label: "{label}",
                aria_haspopup: "dialog",
                aria_busy: busy,
                disabled: busy,
                onclick: move |_| open.set(true),
                Icon { glyph: Glyph::Plus }
            }
            ActionSheet { open, title: label.clone(), label: label.clone(),
                {items(("more-item", None))}
            }
        };
    }
    rsx! {
        div { class: "pane-menu seed-add-menu",
            onkeydown: move |evt: KeyboardEvent| {
                if evt.key() == Key::Escape {
                    open.set(false);
                }
            },
            button { class: "icon-btn sm seed-add",
                r#type: "button",
                title: "{label}",
                aria_label: "{label}",
                aria_haspopup: "menu",
                aria_expanded: "{open()}",
                aria_busy: busy,
                disabled: busy,
                onclick: move |_| open.toggle(),
                Icon { glyph: Glyph::Plus }
            }
            if open() {
                div { class: "pane-menu-backdrop", onclick: move |_| open.set(false) }
                div { class: "pane-menu-list",
                    role: "menu",
                    aria_label: "{label}",
                    // An item's press bubbles here once it has run.
                    onclick: move |_| open.set(false),
                    {items(("pane-menu-item", Some("menuitem")))}
                }
            }
        }
    }
}

/// Under a card's header: the Add under way at its number, and why the last
/// one was refused. Shown collapsed or not, since the person just asked.
#[component]
pub(in crate::ui) fn NumberWork(seed: SeedId, index: u32) -> Element {
    let work = use_context::<SeedWork>();
    let adding = (work.adding)().get(&(seed, index)).copied().flatten();
    let error = (work.errors)().get(&(seed, index)).cloned();
    rsx! {
        if let Some(kind) = adding {
            p { class: "muted seed-note", role: "status",
                "Adding the {kind.label()}…"
                if matches!(kind, SeedKind::Vector { scheme } if scheme.is_stateful()) {
                    " Making its keys. This takes a few seconds."
                }
            }
        }
        if let Some(error) = error {
            p { class: "error seed-note", role: "alert", "{error}" }
        }
    }
}
