//! The dialogs of an account's and a sub-account's menu: naming it, choosing
//! its default wallet, and removing the account.

use super::*;
use wallet_core::SeedWallets;

/// A name in a field, and Save. `on_save` answers why it was refused, and
/// the dialog stays open then. With `may_clear` an empty name is saved too,
/// as clearing it.
#[component]
pub(in crate::ui) fn NameModal(
    open: Signal<bool>,
    title: String,
    current: String,
    #[props(default)] may_clear: bool,
    on_save: Callback<String, Result<(), String>>,
) -> Element {
    let mut open = open;
    let mut text = use_signal(String::new);
    let mut error = use_signal(|| None::<String>);
    // The field starts from the current name each time the dialog opens.
    let start = current.clone();
    use_effect(use_reactive!(|(start)| {
        if open() {
            text.set(start.clone());
            error.set(None);
        }
    }));
    if !open() {
        return rsx! {};
    }
    let name = text().trim().to_string();
    let ready = (may_clear || !name.is_empty()) && name != current.trim();
    let mut save = move || {
        let name = text.peek().trim().to_string();
        if !may_clear && name.is_empty() {
            return;
        }
        match on_save.call(name) {
            Ok(()) => open.set(false),
            Err(err) => error.set(Some(err)),
        }
    };
    rsx! {
        div { class: "modal-backdrop", onclick: move |_| open.set(false),
            div { class: "modal", onclick: move |evt| evt.stop_propagation(),
                form { class: "stack",
                    onsubmit: move |evt| {
                        evt.prevent_default();
                        save();
                    },
                    h3 { "{title}" }
                    label { "Name"
                        input {
                            r#type: "text",
                            value: "{text}",
                            autofocus: true,
                            onmounted: move |evt| async move {
                                let _ = evt.set_focus(true).await;
                            },
                            oninput: move |evt| text.set(evt.value()),
                        }
                    }
                    if let Some(err) = error() {
                        p { class: "error", "{err}" }
                    }
                    div { class: "btn-row",
                        button { class: "ghost", r#type: "button",
                            onclick: move |_| open.set(false),
                            "Cancel"
                        }
                        button { class: "primary", r#type: "submit", disabled: !ready, "Save" }
                    }
                }
            }
        }
    }
}

/// Choose which of a number's keys stands for it: the wallet that key's
/// row shows first becomes the number's default wallet, the one that acts,
/// and whose address is given, when the account or sub-account is chosen.
/// Which of a key's wallets stands for the key is chosen from its row.
#[component]
pub(in crate::ui) fn DefaultModal(
    open: Signal<bool>,
    seed: SeedId,
    /// "Treasury", or "Treasury · 1 · Payroll".
    name: String,
    number: NumberView,
) -> Element {
    let session = use_context::<Session>();
    let mut open = open;
    let rows: Vec<KeyRowView> = number
        .rows()
        .into_iter()
        .filter(|row| row.default.is_some())
        .collect();
    let now = rows
        .iter()
        .find(|row| row.number_default)
        .map(|row| row.scheme);
    let mut chosen = use_signal(|| now);
    let mut error = use_signal(|| None::<String>);
    use_effect(use_reactive!(|(now)| {
        if open() {
            chosen.set(now);
            error.set(None);
        }
    }));
    if !open() {
        return rsx! {};
    }
    let index = number.index;
    let kinds: Vec<(SchemeId, Option<SeedKind>)> =
        rows.iter().map(|row| (row.scheme, row.default)).collect();
    let save = move |_| {
        let Some(kind) = kinds
            .iter()
            .find(|(scheme, _)| Some(*scheme) == chosen())
            .and_then(|(_, kind)| *kind)
        else {
            return;
        };
        match session.set_default(seed, index, Some(kind)) {
            Ok(()) => open.set(false),
            Err(err) => error.set(Some(err.to_string())),
        }
    };
    rsx! {
        div { class: "modal-backdrop", onclick: move |_| open.set(false),
            div { class: "modal", onclick: move |evt| evt.stop_propagation(),
                div { class: "stack",
                    h3 { "Default wallet of {name}" }
                    p { class: "lede", "The default wallet is the one that acts, and whose address is given, when this is chosen. Choose a key: the wallet its row shows first becomes the default. Which of a key's wallets its row shows first is chosen from that wallet's menu." }
                    div { class: "seed-default-list", role: "radiogroup", aria_label: "Default wallet",
                        for row in rows {
                            if let Some((kind, wallet)) = row.head() {
                                label { class: "check", key: "{row.scheme.label()}",
                                    input {
                                        r#type: "radio",
                                        name: "seed-default",
                                        checked: chosen() == Some(row.scheme),
                                        onchange: {
                                            let scheme = row.scheme;
                                            move |_| chosen.set(Some(scheme))
                                        },
                                    }
                                    span { class: "chip kind", "{row.scheme.label()}" }
                                    if kind != SeedKind::Key {
                                        span { class: "chip kind", "{row_chip(kind, &wallet.label).word}" }
                                    }
                                    span { class: "muted", "{wallet.label}" }
                                }
                            }
                        }
                    }
                    if let Some(err) = error() {
                        p { class: "error", "{err}" }
                    }
                    div { class: "btn-row",
                        button { class: "ghost", onclick: move |_| open.set(false), "Cancel" }
                        button { class: "primary", disabled: chosen() == now, onclick: save, "Save" }
                    }
                }
            }
        }
    }
}

/// Remove an account, asking whether its wallets go with it or stay as
/// wallets of their own. A refusal, such as an XMSS wallet that needs the
/// account, is shown here and the dialog stays open.
#[component]
pub(in crate::ui) fn RemoveSeedModal(
    open: Signal<bool>,
    seed: SeedId,
    label: String,
    wallets: usize,
    /// The short mark of its recovery phrase, which tells it from another
    /// account of the same name.
    mark: String,
) -> Element {
    let session = use_context::<Session>();
    let mut open = open;
    let mut keep = use_signal(|| true);
    let mut typed = use_signal(String::new);
    let mut error = use_signal(|| None::<String>);
    use_effect(move || {
        if open() {
            keep.set(true);
            typed.set(String::new());
            error.set(None);
        }
    });
    if !open() {
        return rsx! {};
    }
    // What the account keeps of its phrase cannot be shown again, and its
    // wallets' keys go with them when they are removed: the name is typed to
    // confirm either way.
    let confirmed = typed().trim() == label.trim();
    let remove = move |_| {
        let wallets = if keep() {
            SeedWallets::Keep
        } else {
            SeedWallets::Remove
        };
        match session.remove_seed(seed, wallets) {
            Ok(()) => open.set(false),
            Err(err) => error.set(Some(crate::actions::sentence(err))),
        }
    };
    let count = match wallets {
        1 => "its wallet".to_string(),
        n => format!("its {n} wallets"),
    };
    rsx! {
        div { class: "modal-backdrop", onclick: move |_| open.set(false),
            div { class: "modal", onclick: move |evt| evt.stop_propagation(),
                div { class: "stack",
                    h3 { "Remove {label}" }
                    p { class: "lede", "This removes the account from this device, with what it keeps of its recovery phrase, which cannot be shown again. Nothing on chain changes." }
                    p { class: "muted",
                        title: "What names this account's recovery phrase. The same words typed in again show the same.",
                        "Its recovery phrase is marked "
                        code { class: "seed-mark", "{mark}" }
                        "."
                    }
                    if wallets > 0 {
                        div { class: "seed-remove-choice", role: "radiogroup", aria_label: "Its wallets",
                            label { class: "check",
                                input {
                                    r#type: "radio",
                                    name: "seed-remove",
                                    checked: keep(),
                                    onchange: move |_| keep.set(true),
                                }
                                span { "Keep {count} as wallets of their own. Each keeps its key." }
                            }
                            label { class: "check",
                                input {
                                    r#type: "radio",
                                    name: "seed-remove",
                                    checked: !keep(),
                                    onchange: move |_| keep.set(false),
                                }
                                span { "Remove {count} too, with their keys." }
                            }
                        }
                    }
                    label { "Type {label} to confirm"
                            input {
                                r#type: "text",
                                value: "{typed}",
                                oninput: move |evt| typed.set(evt.value()),
                            }
                    }
                    if let Some(err) = error() {
                        p { class: "error", "{err}" }
                    }
                    div { class: "btn-row",
                        button { class: "ghost", onclick: move |_| open.set(false), "Cancel" }
                        button { class: "danger solid", disabled: !confirmed, onclick: remove, "Remove account" }
                    }
                }
            }
        }
    }
}
