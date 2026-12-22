//! The question asked before an account's XMSS wallet is added, whenever
//! the chain shows no sign of another copy: it was read and showed no use,
//! or could not be read (`wallet_core::vector::xmss_arrival`). Words made
//! on this device are asked about too: they may have been typed into
//! another device since, which holds the wallet. What is asked is whether
//! any other device or copy holds the wallet now, or ever signed with it: a
//! copy that holds it and has not signed yet leaves nothing on chain, and
//! signs from the same first leaf.
//!
//! **Yes, or not sure** is the primary and has the focus: the wallet comes
//! in restored and moves to its next key before it signs. **No** adds it
//! fresh, and is offered only when the chain was read, or on a device with
//! no node at all: a device with a node that did not answer adds it
//! restored or not at all. **Cancel** (and Escape, and a press outside it)
//! adds nothing.

use super::number::{add_xmss_answered, number_name, sub_label_of};
use super::*;
use wallet_core::vector::XmssSeen;

/// The XMSS wallet of number `index` of an account, asked about before it
/// is added.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) struct XmssAsk {
    pub seed: SeedId,
    pub account_label: String,
    pub index: u32,
    /// What the chain was read before asking, and what it showed.
    pub check: crate::actions::wallets::XmssCheck,
}

impl XmssAsk {
    /// What the chain showed, for the words of the question.
    pub fn seen(&self) -> XmssSeen {
        match self.check.arrival {
            wallet_core::vector::XmssArrival::Ask(seen) => seen,
            _ => XmssSeen::Unread,
        }
    }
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
    /// Whether [`XMSS_NO`] is offered.
    pub offers_no: bool,
}

/// The answer that adds the wallet restored: the primary, focused first.
pub(in crate::ui) const XMSS_YES: &str = "Yes, or not sure";
/// The answer that adds it fresh.
pub(in crate::ui) const XMSS_NO: &str = "No, only this device";

/// What every reading of the chain leaves unseen.
const UNSEEN: &str = "That does not prove no other copy holds it: a copy that has not signed yet, a signature that never landed, one on another cluster, or an account closed and created again leaves nothing to see.";

/// The question for the XMSS wallet `name` (as its row names it). `seen`
/// is what the chain showed; `online` when this device has a node at all.
pub(in crate::ui) fn xmss_question(name: &str, seen: XmssSeen, online: bool) -> XmssQuestion {
    let offers_no = seen != XmssSeen::Unread || !online;
    let chain = match seen {
        XmssSeen::NoAccount => format!(
            "The chain shows no account of this key on this cluster. {UNSEEN}"
        ),
        XmssSeen::Unusable => format!(
            "What is at this key's address on this cluster is not an account it signs for, so the chain shows nothing of the key. {UNSEEN}"
        ),
        XmssSeen::SetUpHere => format!(
            "The chain shows the account this device set up, holding its first key with every leaf left: no signature of it landed. Setting an account up takes no signature of its key: if this device set it up for a wallet kept on another device, that device holds the key, so answer {XMSS_YES}. {UNSEEN}"
        ),
        XmssSeen::Unread if online => "The node did not answer, so the chain could not be checked. Without it, this device adds the wallet only restored. To have the choice, Cancel and try again once the node answers.".into(),
        XmssSeen::Unread => {
            "This device has no node, so the chain was not checked: only you can tell.".into()
        }
    };
    let yes = format!(
        "{XMSS_YES}: it comes in restored, and moves to its next key before it signs anything else, one transaction its fee payer pays for."
    );
    XmssQuestion {
        title: format!("Does another device hold the XMSS key of {name}?"),
        lede: "An XMSS key must sign from one device only. Each signature uses one leaf of the key, and a leaf used twice gives the key away: whoever sees both signatures can sign for the account. This device cannot tell where else this account's words are: made here and typed into another device, typed in here from another, or added here before. Another copy may hold this wallet: another device, another app, a backup, one lost. Does any other device or copy hold it now, or has one ever signed with it?".into(),
        chain,
        cost: if offers_no {
            format!(
                "{yes} {XMSS_NO}: it signs from its first leaf, and this device must be the only one that ever signs with this key. A fresh XMSS wallet lives on one device only: if these words are added anywhere else later, answer {XMSS_YES} there."
            )
        } else {
            yes
        },
        offers_no,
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
    let seen = ask.seen();
    rsx! {
        XmssQuestionModal {
            name,
            seen,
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
/// Cancel, Escape or a press outside it.
#[component]
pub(in crate::ui) fn XmssQuestionModal(
    name: String,
    seen: XmssSeen,
    on_answer: EventHandler<Option<bool>>,
) -> Element {
    let network = crate::state::use_network();
    let XmssQuestion {
        title,
        lede,
        chain,
        cost,
        offers_no,
    } = xmss_question(&name, seen, network.is_some());
    let close = move || on_answer.call(None);
    let no = move |_| on_answer.call(Some(false));
    let yes = move |_| on_answer.call(Some(true));
    rsx! {
        Modal {
            title: title.clone(),
            class: "xmss-ask",
            on_dismiss: move |_| close(),
            div { class: "stack",
                h3 { "{title}" }
                p { class: "lede", "{lede}" }
                p { class: "muted", "{chain}" }
                p { class: "muted", "{cost}" }
                div { class: "btn-row",
                    button { class: "ghost",
                        r#type: "button",
                        onclick: move |_| close(),
                        "Cancel"
                    }
                    if offers_no {
                        button {
                            r#type: "button",
                            onclick: no,
                            "{XMSS_NO}"
                        }
                    }
                    button { class: "primary",
                        r#type: "button",
                        onclick: yes,
                        "{XMSS_YES}"
                    }
                }
            }
        }
    }
}
