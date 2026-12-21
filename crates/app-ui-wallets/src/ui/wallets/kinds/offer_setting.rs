//! Whether a wallet is offered in the wallet picker and to sites (D26): the
//! tick in a wallet's Settings, the Settings of a hot key, which hold that
//! and whether the fees it pays are refilled (D29), and the note on a row of
//! a wallet that is not offered.

use super::*;
use crate::ui::{NoteTip, NoteTone};

/// What the tick says.
pub(in crate::ui) const OFFER_LABEL: &str = "Offer in the wallet picker and to sites";

/// The tick, with what it does as its tooltip.
#[component]
pub(in crate::ui) fn OfferSetting(offered: bool, on_change: EventHandler<bool>) -> Element {
    rsx! {
        div { class: "stack offer-setting",
            label { class: "check",
                title: "Off: hidden from the wallet picker and from sites that ask to connect. A site already given it keeps it.",
                input {
                    r#type: "checkbox",
                    checked: offered,
                    onchange: move |evt| on_change.call(evt.checked()),
                }
                span { "{OFFER_LABEL}" }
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

/// The Settings of a hot key: whether the fees it pays for other wallets
/// come back to it, and whether it is offered. Writes nothing until Save, as
/// every wallet's Settings.
#[component]
pub(in crate::ui) fn KeySettingsDialog(
    wallet: WalletSummary,
    on_close: EventHandler<()>,
) -> Element {
    let session = use_context::<Session>();
    let id = wallet.id;
    let stored = wallet.offered;
    let mut offered = use_signal(|| stored);
    let stored_refill = wallet.refill_fees;
    let refill = use_signal(|| stored_refill);
    let mut error = use_signal(|| None::<String>);
    let dirty = offered() != stored || refill() != stored_refill;
    let save = move |_| {
        error.set(None);
        let offered = offered();
        let refill = refill();
        session.when_unlocked(CHANGE_WALLET, move || {
            let saved = match refill == stored_refill {
                true => Ok(()),
                false => session.set_refill_fees(id, refill),
            }
            .and_then(|()| match offered == stored {
                true => Ok(()),
                false => session.set_wallet_offered(id, offered),
            });
            match saved {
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
                    FeeRefillTick { checked: refill }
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
                            onclick: move |_| on_close.call(()),
                            "Cancel"
                        }
                        button { class: "primary",
                            r#type: "button",
                            disabled: !dirty,
                            onclick: save,
                            "Save"
                        }
                    }
                }
            }
        }
    }
}
