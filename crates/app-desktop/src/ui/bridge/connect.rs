//! A site asking which accounts it may see.

use super::*;
use wallet_core::{offer, ShareableAccount};

/// What the connect and sign-in requests say when no wallet is offered to
/// sites.
pub(super) const NONE_OFFERED: &str =
    "No wallet is offered to sites. Turn it on in a wallet's Settings, on Wallets.";

#[component]
pub(in crate::ui) fn ConnectRequest(current: BridgePrompt, on_close: EventHandler<()>) -> Element {
    let session = use_context::<Session>();
    let origin = current.origin.clone();
    let start = use_hook(move || session.site_choice(&origin));
    let order = start.choice.order.clone();
    // What it opened with, and any wallet offered that was added since
    // (D26). The rule is `offer`'s; the order is the opening one.
    let shareable = session.shareable_accounts();
    let any_shareable = !shareable.is_empty();
    let listed = offer(&shareable, |account| order.contains(&account.pubkey)).listed;
    let accounts = in_order(listed, &order);
    let none_offered = start.none_offered;
    let current_key = start.choice.current;
    let current_is_new = start.choice.current_is_new;
    // Kept in the order they were ticked: the first goes to the site first.
    let mut chosen = use_signal(|| start.choice.ticked.clone());
    let armed = use_armed(!chosen.read().is_empty());
    let mut remember = use_signal(|| start.remembered);
    let approve_id = current.id.clone();
    let reject_id = current.id.clone();
    let block_id = current.id.clone();

    rsx! {
        RequestHead { current: current.clone(), title: "Connect".to_string(), on_close }
        div { class: "request-body",
            p { class: "muted", "{current.detail}" }
            if !any_shareable {
                p { class: "warn", "This device has no account to share. Add a wallet first." }
            } else if none_offered {
                p { class: "warn", "{NONE_OFFERED}" }
            }
            for account in accounts {
                label { class: "check", key: "{account.pubkey}",
                    input {
                        r#type: "checkbox",
                        checked: chosen.read().contains(&account.pubkey),
                        onchange: move |evt| {
                            let mut list = chosen.write();
                            list.retain(|known| *known != account.pubkey);
                            if evt.checked() {
                                list.push(account.pubkey);
                            }
                        },
                    }
                    AddressRow { pubkey: account.pubkey, no_copy: true }
                    if current_key == Some(account.pubkey) {
                        SelectedChip { text: "current", title: "The wallet the app is acting as" }
                    }
                }
            }
            if current_is_new {
                p { class: "hint",
                    "This site has not seen your current wallet. Tick it to show it."
                }
            }
            label { class: "check",
                input {
                    r#type: "checkbox",
                    checked: remember(),
                    onchange: move |evt| remember.set(evt.checked()),
                }
                span { "Remember this connection" }
            }
        }
        div { class: "btn-row",
            button {
                class: "danger btn-lead",
                title: "Reject this request and every request this site makes from now on.",
                onclick: move |_| {
                    session.bridge_block(&block_id);
                },
                "Block site"
            }
            button {
                onclick: move |_| {
                    session.bridge_answer(&reject_id, BridgeAnswer::Rejected);
                },
                "Reject"
            }
            button {
                class: "primary",
                disabled: !armed,
                onclick: move |_| {
                    let held = session.shareable_accounts();
                    let shared: Vec<ShareableAccount> = chosen
                        .read()
                        .iter()
                        .filter_map(|key| held.iter().find(|account| account.pubkey == *key))
                        .cloned()
                        .collect();
                    session.bridge_connect(&approve_id, shared, remember());
                },
                "Approve"
            }
        }
    }
}

/// `accounts` in `order`, and any added since it was worked out after them.
fn in_order(mut accounts: Vec<ShareableAccount>, order: &[Pubkey]) -> Vec<ShareableAccount> {
    accounts.sort_by_key(|account| {
        order
            .iter()
            .position(|key| *key == account.pubkey)
            .unwrap_or(order.len())
    });
    accounts
}
