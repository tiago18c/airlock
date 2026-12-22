//! The dialogs that add a sub-account with its name (D24) and remove an
//! empty one (D25). What may be added or removed is decided in `wallet-core`;
//! these ask, and show its answer.

use super::*;
use crate::actions::job::Job;

/// "Add sub-account 3": a name, which may be left empty, then Cancel or
/// Add. `number` is the number it adds, and `None` closes it. A refusal is
/// shown here and the dialog stays open.
#[component]
pub(in crate::ui) fn AddSubModal(seed: SeedId, number: Signal<Option<u32>>) -> Element {
    let session = use_context::<Session>();
    let work = use_context::<SeedWork>();
    let mut number = number;
    let mut text = use_signal(String::new);
    let mut error = use_signal(|| None::<String>);
    let busy = use_signal(|| false);
    // Each time it opens, the field starts empty.
    let shown = number();
    use_effect(use_reactive!(|(shown)| {
        if shown.is_some() {
            text.set(String::new());
            error.set(None);
        }
    }));
    let Some(index) = shown else {
        return rsx! {};
    };
    let mut close = move || {
        if !*busy.peek() {
            number.set(None);
        }
    };
    let mut add = move || {
        let Some(job) = Job::start(session, busy) else {
            return;
        };
        let name = Some(text.peek().clone()).filter(|name| !name.trim().is_empty());
        error.set(None);
        work.set_adding((seed, 0), Some(Adding::Sub));
        crate::actions::spawn_app_task(async move {
            let added = session.add_sub(seed, index, name).await;
            work.set_adding((seed, 0), None);
            let here = job.finish();
            match added {
                Ok(()) => {
                    // A card folded at this number before it was removed
                    // comes back open.
                    let fold = fold_key(seed, Some(index));
                    if is_collapsed(&fold) {
                        toggle_collapsed(&fold);
                    }
                    if here {
                        number.set(None);
                    }
                }
                Err(err) if here => error.set(Some(crate::actions::sentence(err))),
                Err(_) => {}
            }
        });
    };
    rsx! {
        div { class: "modal-backdrop", onclick: move |_| close(),
            div { class: "modal",
                role: "dialog",
                aria_modal: "true",
                aria_label: "Add sub-account {index}",
                onclick: move |evt| evt.stop_propagation(),
                onkeydown: move |evt: KeyboardEvent| {
                    if evt.key() == Key::Escape {
                        close();
                    }
                },
                form { class: "stack",
                    onsubmit: move |evt| {
                        evt.prevent_default();
                        add();
                    },
                    h3 { "Add sub-account {index}" }
                    p { class: "lede", "Another set of keys from the same recovery phrase. Its name is only on this device, and can be left empty." }
                    label { "Name"
                        input {
                            r#type: "text",
                            value: "{text}",
                            placeholder: "Sub-account",
                            autofocus: true,
                            disabled: busy(),
                            onmounted: move |evt| async move {
                                let _ = evt.set_focus(true).await;
                            },
                            oninput: move |evt| text.set(evt.value()),
                        }
                    }
                    if let Some(err) = error() {
                        p { class: "error", role: "alert", "{err}" }
                    }
                    div { class: "btn-row",
                        button { class: "ghost", r#type: "button",
                            disabled: busy(),
                            onclick: move |_| close(),
                            "Cancel"
                        }
                        button { class: "primary", r#type: "submit",
                            disabled: busy(),
                            aria_busy: busy(),
                            if busy() { "Adding…" } else { "Add" }
                        }
                    }
                }
            }
        }
    }
}

/// Ask before removing an empty sub-account. `keys` is how many
/// post-quantum keys were added there, which go with it.
#[component]
pub(in crate::ui) fn RemoveSubModal(
    open: Signal<bool>,
    seed: SeedId,
    index: u32,
    /// Its name in a sentence: "Payroll", "sub-account 2".
    name: String,
    keys: usize,
) -> Element {
    let session = use_context::<Session>();
    let mut open = open;
    let mut error = use_signal(|| None::<String>);
    use_effect(move || {
        if open() {
            error.set(None);
        }
    });
    if !open() {
        return rsx! {};
    }
    let remove = move |_| match session.remove_sub(seed, index) {
        Ok(()) => {
            let fold = fold_key(seed, Some(index));
            if is_collapsed(&fold) {
                toggle_collapsed(&fold);
            }
            open.set(false);
        }
        Err(err) => error.set(Some(crate::actions::sentence(err))),
    };
    let keys_go = match keys {
        0 => None,
        1 => Some("Its post-quantum key goes with it.".to_string()),
        n => Some(format!("Its {n} post-quantum keys go with it.")),
    };
    rsx! {
        div { class: "modal-backdrop", onclick: move |_| open.set(false),
            div { class: "modal",
                role: "dialog",
                aria_modal: "true",
                aria_label: "Remove {name}",
                onclick: move |evt| evt.stop_propagation(),
                onkeydown: move |evt: KeyboardEvent| {
                    if evt.key() == Key::Escape {
                        open.set(false);
                    }
                },
                div { class: "stack",
                    h3 { "Remove {name}" }
                    p { class: "lede",
                        "It has no wallets. "
                        if let Some(keys_go) = keys_go {
                            "{keys_go} "
                        }
                        "Nothing on chain changes, and the recovery phrase makes the same keys when it is added again."
                    }
                    if let Some(err) = error() {
                        p { class: "error", role: "alert", "{err}" }
                    }
                    div { class: "btn-row",
                        button { class: "ghost", onclick: move |_| open.set(false), "Cancel" }
                        button { class: "danger solid", onclick: remove, "Remove" }
                    }
                }
            }
        }
    }
}
