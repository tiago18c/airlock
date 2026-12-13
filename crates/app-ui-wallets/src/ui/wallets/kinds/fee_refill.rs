//! A fee payer refilled by the wallet it pays for (D29): the tick, which
//! every wallet that can pay fees has in its Settings. A hot key's Settings
//! are `KeySettingsDialog`, with whether it is offered.
//!
//! The tick only says what the wallet wants. Whether a transaction gets the
//! refill, and how much, is `wallet_core::refill`'s, when the transaction is
//! rebuilt for the wallet it pays for.

use super::*;

/// "Refill the fees it pays", with the line that says what it does.
/// `checked` is what Save would write.
#[component]
pub(in crate::ui) fn FeeRefillTick(checked: Signal<bool>) -> Element {
    let mut checked = checked;
    rsx! {
        div { class: "stack fee-refill",
            label { class: "check",
                input {
                    r#type: "checkbox",
                    checked: checked(),
                    onchange: move |evt| checked.set(evt.checked()),
                }
                " Refill the fees it pays"
            }
            p { class: "hint",
                "When this wallet pays the fee of another wallet's transaction, that wallet sends the fee back in the same transaction."
            }
        }
    }
}
