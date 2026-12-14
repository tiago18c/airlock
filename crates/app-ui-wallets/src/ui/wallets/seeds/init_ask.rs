//! The dialog that asks, right after an account's programmatic signer (EPS)
//! or Vector wallet is added on Wallets, whether to set it up on chain now
//! (D30): a signer's nonce account, a Vector wallet's account. Its action is
//! the one the wallet's own button runs, through the same function, and goes
//! where that goes: Review and Sign. Nothing is signed or sent from here.
//! **Not now** leaves the wallet with its note and its button.

use super::number::{number_name, sub_label_of};
use super::*;
use crate::ui::wallets::kinds::{rent_note, VectorReads};
use crate::ui::wallets::CHANGE_WALLET;
use std::rc::Rc;

/// A wallet of an account just added, whose setup on chain is asked about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) struct InitAsk {
    pub seed: SeedId,
    pub account_label: String,
    pub index: u32,
    pub kind: SeedKind,
    /// The wallet added.
    pub wallet: WalletId,
    /// The network it was added on, whose read of the number is waited for.
    pub network: String,
}

/// Whether to ask, once a wallet of `kind` is added.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum InitAnswer {
    /// The chain's answer is not in yet.
    Wait,
    /// Open the dialog.
    Ask,
    /// Nothing to ask, or no way to know: the wallet keeps its note and button.
    Leave,
}

/// What the screen knows of a wallet just added, for [`init_answer`].
#[derive(Clone, Copy, Debug)]
pub(in crate::ui) struct InitFacts<'a> {
    pub kind: SeedKind,
    /// The read of its number made after it was added. `None` until it is in.
    pub read: Option<&'a StatusRead>,
    /// The app has a network to read and send with.
    pub online: bool,
    pub unlocked: bool,
    /// This device holds what signs for the wallet: the account's seed.
    pub held: bool,
    /// A signer whose record already names its nonce account.
    pub has_nonce: bool,
}

/// Whether to ask to set up a wallet just added (D30). Only a programmatic
/// signer with no nonce account and a Vector wallet whose account the chain
/// does not have are asked about, online, unlocked and on the device that
/// holds the account's seed, once the read after the add has answered. A read
/// that failed cannot tell, so nothing is asked and the button stays.
///
/// The read says nothing of a signer's nonce account, which only its record
/// names: a signer is asked about whenever its record names none, as its note
/// and button show then.
pub(in crate::ui) fn init_answer(facts: InitFacts) -> InitAnswer {
    let InitFacts {
        kind,
        read,
        online,
        unlocked,
        held,
        has_nonce,
    } = facts;
    let needs = match kind {
        SeedKind::Key => false,
        SeedKind::Signer => !has_nonce,
        SeedKind::Vector { .. } => true,
    };
    if !needs || !online || !unlocked || !held {
        return InitAnswer::Leave;
    }
    let found = match read {
        None => return InitAnswer::Wait,
        Some(StatusRead::Failed(_)) => return InitAnswer::Leave,
        Some(StatusRead::Read(found)) => found,
    };
    match kind {
        SeedKind::Key => InitAnswer::Leave,
        SeedKind::Signer => InitAnswer::Ask,
        SeedKind::Vector { .. } => match found.iter().find(|status| status.kind == kind) {
            // Not there, or part way through its creation, here or on
            // another device: Initialize creates it, or goes on with it.
            Some(KindStatus {
                vector: Some(VectorState::Absent | VectorState::PartWay { .. }) | None,
                ..
            }) => InitAnswer::Ask,
            // On chain already (set up from this phrase elsewhere), or an
            // account its row says more of.
            Some(KindStatus {
                vector: Some(VectorState::Ready { .. } | VectorState::Unusable(_)),
                ..
            }) => InitAnswer::Leave,
            // A read that says nothing of it cannot tell.
            None => InitAnswer::Leave,
        },
    }
}

/// What initializing spends of a Vector wallet's key, in a sentence. Only the
/// fee payer signs an initialize, so it spends nothing of the key.
fn spends(scheme: SchemeId) -> String {
    match scheme {
        SchemeId::Xmss => {
            "The XMSS key signs nothing for it, so it uses none of its leaves.".into()
        }
        SchemeId::Ed25519 | SchemeId::Falcon512 | SchemeId::MlDsa44 | SchemeId::Mayo2 => {
            format!("The {} key signs nothing for it.", scheme.label())
        }
    }
}

/// The dialog of [`InitAsk`], drawn once the read after the add says to ask.
/// While it waits nothing is drawn; when it is not to ask, it lets go.
/// **Not now** (and Escape, and a press outside it) closes it; the action
/// runs the wallet's own, and a refusal shows under the buttons, as it does
/// under the wallet's own button. Tab stays inside.
#[component]
pub(in crate::ui) fn InitAskModal(ask: InitAsk) -> Element {
    let session = use_context::<Session>();
    let work = use_context::<SeedWork>();
    let network = crate::state::use_network();
    let reads = try_use_context::<VectorReads>();
    let mut error = use_signal(|| None::<String>);
    let mut busy = use_signal(|| false);
    let mut focus = use_signal(Vec::<Option<Rc<MountedData>>>::new);
    let mut at = use_signal(|| 1usize);
    let InitAsk {
        seed,
        account_label,
        index,
        kind,
        wallet: id,
        network: on,
    } = ask.clone();
    let key: NumberKey = (on.clone(), seed, index);
    let statuses = (work.statuses)();
    // Part way through its creation: `left` of `of` transactions to come.
    let part_way =
        match statuses.get(&key) {
            Some(StatusRead::Read(found)) => found
                .iter()
                .find(|status| status.kind == kind)
                .and_then(|status| match status.vector {
                    Some(VectorState::PartWay { left, of, .. }) => Some((left, of)),
                    _ => None,
                }),
            _ => None,
        };
    let listed = (session.wallets)();
    let held = listed.seeds_held.contains(&seed);
    let wallet = listed.summaries.iter().find(|wallet| wallet.id == id);
    let contract = wallet.as_ref().and_then(|wallet| wallet.contract.clone());
    // The wallet added is still here, and is of the kind asked about.
    let still = match kind {
        SeedKind::Key => false,
        SeedKind::Signer => contract
            .as_ref()
            .is_some_and(|kind| kind.signer_authority().is_some()),
        SeedKind::Vector { .. } => contract
            .as_ref()
            .and_then(WalletKind::vector_settings)
            .is_some(),
    };
    // What the fee payer pays of a Vector wallet's account rent.
    let account = contract.as_ref().and_then(WalletKind::vector_account);
    let mut rent = use_signal(|| None::<wallet_flows::vector::CreationRent>);
    use_effect(use_reactive!(|(account, part_way)| {
        let _ = part_way;
        let (SeedKind::Vector { scheme }, Some(account), Some(network)) = (kind, account, network)
        else {
            return;
        };
        spawn(async move {
            let Ok(rpc) = network.rpc() else {
                return;
            };
            if let Ok(cost) =
                wallet_flows::vector::creation_rent(rpc.as_ref(), scheme, &account).await
            {
                rent.set(Some(cost));
            }
        });
    }));
    let answer = if still && session.network_key() == on {
        init_answer(InitFacts {
            kind,
            read: statuses.get(&key),
            online: network.is_some(),
            unlocked: session.is_unlocked(),
            held,
            has_nonce: contract
                .as_ref()
                .and_then(WalletKind::signer_nonce)
                .is_some(),
        })
    } else {
        InitAnswer::Leave
    };
    // Asked once, and then kept while it is open: what it does changes the
    // wallet, and pressing it must not make it vanish on a guess.
    let mut shown = use_signal(|| false);
    let open = shown() || answer == InitAnswer::Ask;
    use_effect(use_reactive!(|(answer, open)| {
        if answer == InitAnswer::Ask && !*shown.peek() {
            shown.set(true);
        } else if answer == InitAnswer::Leave && !open {
            work.ask_init(None);
        }
    }));
    if !open {
        return rsx! {};
    }

    let sub_label = sub_label_of(&listed.seeds, seed, index);
    let name = format!(
        "{} of {}",
        kind.chip(),
        number_name(&account_label, index, sub_label.as_deref())
    );
    let (title, lede, cost, action) = match kind {
        SeedKind::Signer => (
            format!("Create the nonce account of {name}?"),
            "This programmatic signer needs a nonce account on chain before it can act: the nonce is what stops a signed message from running twice.".to_string(),
            "Its fee payer pays the account's rent. You review and sign it first.".to_string(),
            "Create nonce account",
        ),
        SeedKind::Vector { scheme } => {
            let rent = rent().map(rent_note);
            let rent = rent.as_deref().map_or_else(
                || "It pays the account's rent too, which comes back when the wallet is closed. ".to_string(),
                |rent| format!("{rent} "),
            );
            let spends = spends(scheme);
            match part_way {
                Some((left, of)) => (
                    format!("Go on initializing {name}?"),
                    format!(
                        "This Vector wallet's account was begun, here or on another device, and {} still to come. It can receive now, but cannot send until they land.",
                        if left == 1 {
                            format!("the last of the {of} transactions that create it is")
                        } else {
                            format!("{left} of the {of} transactions that create it are")
                        }
                    ),
                    format!(
                        "Initialize goes on from where the chain has it, one transaction after another. Its fee payer pays their fees. {rent}{spends} You review and sign each first."
                    ),
                    "Continue",
                ),
                None => (
                    format!("Initialize {name}?"),
                    "This Vector wallet can receive now, but cannot send until its account is initialized on chain.".to_string(),
                    match scheme.initialize_transactions(None).len() {
                        1 => format!(
                            "Its fee payer pays the fee. {rent}{spends} You review and sign it first."
                        ),
                        of => format!(
                            "Its account is created by {of} transactions, one after another. Its fee payer pays their fees. {rent}{spends} You review and sign each first."
                        ),
                    },
                    "Initialize",
                ),
            }
        }
        // Never asked about: `init_answer` leaves it.
        SeedKind::Key => return rsx! {},
    };
    let close = move || work.ask_init(None);
    let act = move |_| {
        error.set(None);
        match kind {
            SeedKind::Signer => {
                session.when_unlocked(CHANGE_WALLET, move || {
                    busy.set(true);
                    spawn(async move {
                        let made = crate::actions::wallets::create_nonce(session, id).await;
                        busy.set(false);
                        match made {
                            Ok(()) => close(),
                            Err(err) => error.set(Some(err)),
                        }
                    });
                });
            }
            SeedKind::Vector { .. } => {
                busy.set(true);
                spawn(async move {
                    let made = crate::actions::wallets::initialize_vector(session, id).await;
                    busy.set(false);
                    match made {
                        Ok(()) => {
                            if let Some(reads) = reads {
                                reads.again();
                            }
                            close();
                        }
                        Err(err) => error.set(Some(err)),
                    }
                });
            }
            SeedKind::Key => close(),
        }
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
            div { class: "modal init-ask",
                role: "dialog",
                aria_modal: "true",
                aria_labelledby: "init-ask-title",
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
                    h3 { id: "init-ask-title", "{title}" }
                    p { class: "lede", "{lede}" }
                    p { class: "muted", "{cost}" }
                    if let Some(err) = error() {
                        p { class: "error", role: "alert", "{err}" }
                    }
                    div { class: "btn-row",
                        button { class: "ghost",
                            r#type: "button",
                            onmounted: move |evt| keep(0, evt.data()),
                            onfocus: move |_| at.set(0),
                            onclick: move |_| close(),
                            "Not now"
                        }
                        button { class: "primary",
                            r#type: "button",
                            disabled: busy(),
                            onmounted: move |evt| {
                                let data = evt.data();
                                keep(1, data.clone());
                                async move {
                                    let _ = data.set_focus(true).await;
                                }
                            },
                            onfocus: move |_| at.set(1),
                            onclick: act,
                            if busy() { "Preparing…" } else { "{action}" }
                        }
                    }
                }
            }
        }
    }
}
