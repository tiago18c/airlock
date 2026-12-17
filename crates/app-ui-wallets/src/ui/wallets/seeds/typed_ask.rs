//! What is said before an account's ML-DSA-44 key is added: the key comes
//! with its wallet, at an address it signs for itself, in v2 transactions
//! (SIMD-0759). The format is a proposal no public network takes yet, and
//! may change, the derivation of the address included, so what is sent to
//! it on a real network may never move. **Add wallet** adds the key and
//! its wallet; **Cancel** (and Escape, and a press outside it), which has
//! the focus, adds nothing. The offer of the key's Vector wallet follows
//! (`key_row::VectorAskModal`).

use super::number::{add_key_now, number_name, sub_label_of};
use super::*;
use std::rc::Rc;
use wallet_core::TYPED_SIGNER_PROPOSAL;

/// The key of `scheme` at number `index` of an account, whose wallet is
/// told about before they are added.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) struct TypedAsk {
    pub seed: SeedId,
    pub account_label: String,
    pub index: u32,
    pub scheme: SchemeId,
}

/// What the dialog says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) struct TypedQuestion {
    pub title: String,
    /// What the wallet is.
    pub lede: String,
    /// That its format is a proposal, and what that risks.
    pub proposal: String,
    /// What adding it does.
    pub cost: String,
}

/// The button that adds the key and its wallet.
pub(in crate::ui) const TYPED_ADD: &str = "Add wallet";

/// What is said of the wallet of the `scheme` key of `name` (an account or
/// a sub-account, as its card names it).
pub(in crate::ui) fn typed_question(scheme: SchemeId, name: &str) -> TypedQuestion {
    let scheme = scheme.label();
    TypedQuestion {
        title: format!("Add the {scheme} wallet of {name}?"),
        lede: format!(
            "This adds the {scheme} key of {name}, made from its recovery phrase, as a wallet: an address the key signs for itself, with no program in between. The Vector · {scheme} wallet of {name} is of the same key, at another address, and what it signs for one never passes for the other."
        ),
        proposal: format!(
            "It signs a new kind of transaction, v2 ({TYPED_SIGNER_PROPOSAL}), which is still a proposal. Mainnet, devnet and testnet do not take it yet: on those, nothing sent to this address can be moved until they do. The proposal may change before then, the way this address is made from the key included, and what was sent to it could then stay there for good. Send nothing to it on a real network that you cannot lose."
        ),
        cost: "Adding it puts nothing on chain and costs nothing. On a custom network that takes these transactions it sends and receives like any wallet, and can pay the fees of the other wallets here. Its Vector wallet, which works on every network, is offered next.".into(),
    }
}

/// The dialog of [`TypedAsk`], on the Wallets list.
#[component]
pub(in crate::ui) fn TypedAskModal(ask: TypedAsk) -> Element {
    let session = use_context::<Session>();
    let work = use_context::<SeedWork>();
    let network = crate::state::use_network();
    let listed = (session.wallets)();
    let sub_label = sub_label_of(&listed.seeds, ask.seed, ask.index);
    let name = number_name(&ask.account_label, ask.index, sub_label.as_deref());
    let TypedQuestion {
        title,
        lede,
        proposal,
        cost,
    } = typed_question(ask.scheme, &name);
    let mut focus = use_signal(Vec::<Option<Rc<MountedData>>>::new);
    let mut at = use_signal(|| 0usize);
    let close = move || work.ask_typed(None);
    let add = move |_| {
        let TypedAsk {
            seed,
            account_label,
            index,
            scheme,
        } = ask.clone();
        work.ask_typed(None);
        add_key_now(session, work, network, seed, account_label, index, scheme);
    };
    let mut keep = move |slot: usize, mounted: Rc<MountedData>| {
        let mut all = focus.write();
        if all.len() <= slot {
            all.resize(slot + 1, None);
        }
        all[slot] = Some(mounted);
    };
    let mut cycle = move |back: bool| {
        let all: Vec<Rc<MountedData>> = focus.peek().iter().flatten().cloned().collect();
        if all.is_empty() {
            return;
        }
        let n = all.len();
        let next = if back {
            (at() + n - 1) % n
        } else {
            (at() + 1) % n
        };
        at.set(next);
        let target = all[next].clone();
        spawn(async move {
            let _ = target.set_focus(true).await;
        });
    };
    rsx! {
        div { class: "modal-backdrop", onclick: move |_| close(),
            div { class: "modal typed-ask",
                role: "dialog",
                aria_modal: "true",
                aria_labelledby: "typed-ask-title",
                onclick: move |evt| evt.stop_propagation(),
                onkeydown: move |evt: KeyboardEvent| {
                    if evt.key() == Key::Escape {
                        evt.prevent_default();
                        close();
                    } else if evt.key() == Key::Tab {
                        evt.prevent_default();
                        cycle(evt.modifiers().shift());
                    }
                },
                div { class: "stack",
                    h3 { id: "typed-ask-title", "{title}" }
                    p { class: "lede", "{lede}" }
                    p { class: "warn", role: "note", "{proposal}" }
                    p { class: "muted", "{cost}" }
                    div { class: "btn-row",
                        button { class: "ghost",
                            r#type: "button",
                            onmounted: move |evt| {
                                let data = evt.data();
                                keep(0, data.clone());
                                async move {
                                    let _ = data.set_focus(true).await;
                                }
                            },
                            onfocus: move |_| at.set(0),
                            onclick: move |_| close(),
                            "Cancel"
                        }
                        button { class: "primary",
                            r#type: "button",
                            onmounted: move |evt| keep(1, evt.data()),
                            onfocus: move |_| at.set(1),
                            onclick: add,
                            "{TYPED_ADD}"
                        }
                    }
                }
            }
        }
    }
}
