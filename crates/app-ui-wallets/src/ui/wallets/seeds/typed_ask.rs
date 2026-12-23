//! What is said before an account's ML-DSA-44 key is added: the key comes
//! with its wallet, at an address it signs for itself, in v2 transactions
//! (SIMD-0759). The format is a proposal no public network takes yet, and
//! may change, the derivation of the address included, so what is sent to
//! it on a real network may never move. **Add wallet** adds the key and
//! its wallet; **Cancel** (and Escape, and a press outside it) adds
//! nothing. The offer of the key's Vector wallet follows
//! (`key_row::VectorAskModal`).

use super::number::{add_key_now, number_name, sub_label_of};
use super::*;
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
    rsx! {
        Modal {
            title: title.clone(),
            class: "typed-ask",
            on_dismiss: move |_| close(),
            div { class: "stack",
                h3 { "{title}" }
                p { class: "lede", "{lede}" }
                p { class: "warn", role: "note", "{proposal}" }
                p { class: "muted", "{cost}" }
                div { class: "btn-row",
                    button { class: "ghost",
                        r#type: "button",
                        onclick: move |_| close(),
                        "Cancel"
                    }
                    button { class: "primary",
                        r#type: "button",
                        onclick: add,
                        "{TYPED_ADD}"
                    }
                }
            }
        }
    }
}
