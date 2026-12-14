//! Whether a wallet is offered in the wallet picker and to sites (D26): the
//! tick in a wallet's Settings, the Settings of a hot key, which hold only
//! that, and the note on a row of a wallet that is not offered.

use super::*;
use crate::ui::{NoteTip, NoteTone};

/// What the tick says.
pub(in crate::ui) const OFFER_LABEL: &str = "Offer in the wallet picker and to sites";

/// The tick, and the line under it saying what it does.
#[component]
pub(in crate::ui) fn OfferSetting(offered: bool, on_change: EventHandler<bool>) -> Element {
    rsx! {
        div { class: "stack offer-setting",
            label { class: "check",
                input {
                    r#type: "checkbox",
                    checked: offered,
                    onchange: move |evt| on_change.call(evt.checked()),
                }
                span { "{OFFER_LABEL}" }
            }
            p { class: "hint",
                "Off, it is not listed when you pick the wallet the app acts as, nor when a site asks to connect. It stays on this screen and in every other list, and a site already given it keeps it."
            }
        }
    }
}

/// On the row of a wallet that is not offered: a quiet note, as an icon.
#[component]
pub(in crate::ui) fn NotOfferedNote(wallet: WalletSummary) -> Element {
    if wallet.offered {
        return rsx! {};
    }
    rsx! {
        NoteTip {
            label: "Not offered",
            text: "Not listed in the wallet picker, nor to a site that asks to connect. Turn it on in its Settings.",
            tone: NoteTone::Info,
        }
    }
}

/// The Settings of a hot key: whether it is offered, and nothing else to
/// change. Writes nothing until Save, as every wallet's Settings.
#[component]
pub(in crate::ui) fn KeySettingsDialog(
    wallet: WalletSummary,
    on_close: EventHandler<()>,
) -> Element {
    let session = use_context::<Session>();
    let id = wallet.id;
    let stored = wallet.offered;
    let mut offered = use_signal(|| stored);
    let mut error = use_signal(|| None::<String>);
    let dirty = offered() != stored;
    let save = move |_| {
        error.set(None);
        let offered = offered();
        session.when_unlocked(CHANGE_WALLET, move || {
            match session.set_wallet_offered(id, offered) {
                Ok(()) => on_close.call(()),
                Err(err) => error.set(Some(err.to_string())),
            }
        });
    };
    rsx! {
        div { class: "modal-backdrop", onclick: move |_| if !dirty { on_close.call(()) },
            div {
                class: "modal wide wallet-dialog-modal",
                role: "dialog",
                aria_modal: "true",
                aria_label: "Settings of {wallet.label}",
                onclick: move |evt| evt.stop_propagation(),
                div { class: "stack wallet-dialog",
                    h3 { class: "wallet-details-title",
                        "{wallet.label}"
                        span { class: "muted", "Settings" }
                    }
                    OfferSetting { offered: offered(), on_change: move |on| offered.set(on) }
                    if let Some(err) = error() {
                        p { class: "error", "{err}" }
                    }
                    div { class: "btn-row",
                        if dirty {
                            span { class: "muted wallet-dialog-unsaved", "Not saved yet" }
                        }
                        button { class: "ghost",
                            r#type: "button",
                            title: if dirty { "Close without saving these choices" } else { "" },
                            onclick: move |_| on_close.call(()),
                            "Cancel"
                        }
                        button { class: "primary",
                            r#type: "button",
                            disabled: !dirty,
                            title: if dirty { "Write these choices to the vault" } else { "Nothing has been changed" },
                            onclick: save,
                            "Save"
                        }
                    }
                }
            }
        }
    }
}
