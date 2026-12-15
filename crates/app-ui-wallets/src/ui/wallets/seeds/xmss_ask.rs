//! The question asked before an account's XMSS wallet is added, when another
//! copy of its words may have signed with its key and the chain shows no
//! sign of it: the words were typed in, or the wallet was added here
//! before, and the chain was read and showed no use, or could not be read
//! (`wallet_core::vector::xmss_arrival`).
//!
//! **Yes, or not sure** is the primary and has the focus: the wallet comes
//! in restored and moves to its next key before it signs. **No, never** adds
//! it fresh. **Cancel** (and Escape, and a press outside it) adds nothing.

use super::number::{add_xmss_answered, number_name, sub_label_of};
use super::*;
use std::rc::Rc;

/// The XMSS wallet of number `index` of an account, asked about before it
/// is added.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) struct XmssAsk {
    pub seed: SeedId,
    pub account_label: String,
    pub index: u32,
    /// The chain was read and showed no use. `false`: it was not read.
    pub checked: bool,
    /// What the chain has of the account, taken once the wallet is added.
    pub state: Option<wallet_core::protocol::AccountState>,
}

/// What the question says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) struct XmssQuestion {
    pub title: String,
    /// Why it is asked, and what is at stake.
    pub lede: String,
    /// What the chain said, or that it was not read.
    pub chain: String,
    /// What each answer does, and which to give when unsure.
    pub cost: String,
}

/// The answer that adds the wallet restored: the primary, focused first.
pub(in crate::ui) const XMSS_YES: &str = "Yes, or not sure";
/// The answer that adds it fresh.
pub(in crate::ui) const XMSS_NO: &str = "No, never";

/// The question for the XMSS wallet `name` (as its row names it). `checked`
/// when the chain was read and showed no use; `online` when this device has
/// a node at all.
pub(in crate::ui) fn xmss_question(name: &str, checked: bool, online: bool) -> XmssQuestion {
    XmssQuestion {
        title: format!("Has the XMSS key of {name} ever signed elsewhere?"),
        lede: "This account's words were not made on this device, or its XMSS wallet was added here before, so another copy of them may have signed with this key: another device, another app, a backup, one lost. Each signature uses one leaf of the key, and a leaf used twice gives the key away: whoever sees both signatures can sign for the account.".into(),
        chain: if checked {
            "The chain shows no signature of it: its account is not on this cluster, or holds its first key with every leaf left. That does not prove no copy signed: a signature that never landed, one on another cluster, or an account closed and created again leaves nothing to see.".into()
        } else if online {
            "The chain could not be read just now, so nothing was checked: only you can tell.".into()
        } else {
            "This device has no node, so the chain was not checked: only you can tell.".into()
        },
        cost: format!(
            "{XMSS_YES}: it comes in restored, and moves to its next key before it signs anything else, one transaction its fee payer pays for. {XMSS_NO}: it signs from its first leaf. Answer {XMSS_NO} only if no copy of these words ever signed with this key."
        ),
    }
}

/// The dialog of [`XmssAsk`], on the Wallets list.
#[component]
pub(in crate::ui) fn XmssAskModal(ask: XmssAsk) -> Element {
    let session = use_context::<Session>();
    let work = use_context::<SeedWork>();
    let network = crate::state::use_network();
    let listed = (session.wallets)();
    let sub_label = sub_label_of(&listed.seeds, ask.seed, ask.index);
    let kind = SeedKind::Vector {
        scheme: SchemeId::Xmss,
    };
    let name = format!(
        "{} of {}",
        kind.chip(),
        number_name(&ask.account_label, ask.index, sub_label.as_deref())
    );
    let checked = ask.checked;
    rsx! {
        XmssQuestionModal {
            name,
            checked,
            on_answer: move |answer: Option<bool>| {
                work.ask_xmss(None);
                if let Some(restored) = answer {
                    add_xmss_answered(session, work, network, ask.clone(), restored);
                }
            },
        }
    }
}

/// The question about the XMSS wallet `name`, as a dialog: `on_answer`
/// gets `Some(true)` for restored, `Some(false)` for fresh, `None` for
/// Cancel, Escape or a press outside it. Tab stays inside.
#[component]
pub(in crate::ui) fn XmssQuestionModal(
    name: String,
    checked: bool,
    on_answer: EventHandler<Option<bool>>,
) -> Element {
    let network = crate::state::use_network();
    let mut focus = use_signal(Vec::<Option<Rc<MountedData>>>::new);
    let mut at = use_signal(|| 2usize);
    let XmssQuestion {
        title,
        lede,
        chain,
        cost,
    } = xmss_question(&name, checked, network.is_some());
    let close = move || on_answer.call(None);
    let no = move |_| on_answer.call(Some(false));
    let yes = move |_| on_answer.call(Some(true));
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
            div { class: "modal xmss-ask",
                role: "dialog",
                aria_modal: "true",
                aria_labelledby: "xmss-ask-title",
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
                    h3 { id: "xmss-ask-title", "{title}" }
                    p { class: "lede", "{lede}" }
                    p { class: "muted", "{chain}" }
                    p { class: "muted", "{cost}" }
                    div { class: "btn-row",
                        button { class: "ghost",
                            r#type: "button",
                            onmounted: move |evt| keep(0, evt.data()),
                            onfocus: move |_| at.set(0),
                            onclick: move |_| close(),
                            "Cancel"
                        }
                        button {
                            r#type: "button",
                            onmounted: move |evt| keep(1, evt.data()),
                            onfocus: move |_| at.set(1),
                            onclick: no,
                            "{XMSS_NO}"
                        }
                        button { class: "primary",
                            r#type: "button",
                            onmounted: move |evt| {
                                let data = evt.data();
                                keep(2, data.clone());
                                async move {
                                    let _ = data.set_focus(true).await;
                                }
                            },
                            onfocus: move |_| at.set(2),
                            onclick: yes,
                            "{XMSS_YES}"
                        }
                    }
                }
            }
        }
    }
}
