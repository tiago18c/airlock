//! One programmatic signer or multisig on the Wallets pane.
//!
//! The card says what the wallet is and what needs attention. What can be
//! changed about it opens from its wheel, and what it is made of from its
//! "i", or on a phone both from its sheet of actions: see
//! [`WalletSettingsDialog`] and [`WalletDetailsDialog`].

use super::*;
use crate::ui::{NoteTip, NoteTone};
/// One programmatic signer or multisig on the Wallets pane, with its settings.
#[component]
pub fn ContractWalletRow(
    wallet: WalletSummary,
    current: bool,
    /// What holds an entry of the list, in place of its protocol:
    /// "multisig · 2 of 3", "vector", "signer". `None` for a wallet listed
    /// under its account, which keeps its protocol's chip.
    #[props(default)]
    chip: Option<String>,
    /// It is the default wallet of its account or sub-account.
    #[props(default)]
    is_default: bool,
    /// On an account's card: the kind's chip, and the row is compact.
    #[props(default)]
    compact: Option<String>,
    /// On an account's card: a step under the line of the key that
    /// controls it.
    #[props(default)]
    under_key: bool,
) -> Element {
    let session = use_context::<Session>();
    let wallets = (session.wallets)().summaries.clone();
    let id = wallet.id;
    let route = session.route_of(id);
    let show_balances = crate::state::use_network().is_some();
    let offline_app = !show_balances;
    let lamports = show_balances
        .then(|| {
            wallet.address.and_then(|address| {
                (session.book)()
                    .get(&address)
                    .and_then(|entry| entry.lamports)
            })
        })
        .flatten();
    let kind = chip.or_else(|| wallet.contract.as_ref().and_then(kind_chip));
    let mut confirm_remove = use_signal(|| false);
    let squad = wallet.contract.as_ref().and_then(WalletKind::squad);
    let proposals_offered = crate::state::use_network().is_some();
    let proposals_label = wallet.label.clone();

    let is_vector = wallet
        .contract
        .as_ref()
        .and_then(WalletKind::vector_settings)
        .is_some();
    // Removing it deletes the key kept with it.
    let holds_key = matches!(
        wallet.contract,
        Some(WalletKind::Programmatic {
            authority: Authority::Held { .. },
            ..
        })
    );
    // An Ed25519 signer acts through a nonce account of its own.
    let wants_nonce = !is_vector
        && wallet
            .contract
            .as_ref()
            .is_some_and(|kind| kind.signer_authority().is_some() && kind.signer_nonce().is_none());
    let vector = vector_facts(&wallet, &wallets);
    // The program's account, which keeps the key and nonce; the card's
    // address is its system PDA, where the funds are.
    let vector_account = wallet
        .contract
        .as_ref()
        .and_then(WalletKind::vector_account);
    let dialogs_of = wallet.clone();
    // A phone shortens the address to one line, puts the balance and the
    // card's buttons on one line under it, and the three dots on the
    // name's line: see [`WalletFoot`](crate::ui::wallets::WalletFoot).
    let phone = app_ui_kit::ui::use_phone_layout();
    let can_send = show_balances && wallet.address.is_some();
    // A Vector wallet the chain has no account for yet cannot send, as its
    // card says. Send stays where it is, disabled, and says why.
    let reads = try_use_context::<super::vector_row::VectorReads>();
    let cannot_send = (is_vector
        && vector_account
            .zip(reads)
            .is_some_and(|(account, reads)| reads.uninitialized(&account)))
    .then_some("This Vector wallet cannot send until its account is initialized on this cluster. Initialize it first.");
    let send_title = "Send SOL or a token from this wallet. Sign rebuilds the transfer around it.";
    let send = move |_| {
        session.open_send(SendOpen {
            from: Some(id),
            ..SendOpen::default()
        })
    };
    let proposals = squad.filter(|_| proposals_offered);
    let buttons = rsx! {
        if phone && can_send {
            crate::ui::wallets::WalletSend { send_title, cannot_send, on_send: send }
        }
        if let Some(squad) = proposals {
            button { class: "sm",
                title: "Browse this multisig's proposals, and approve or execute them",
                onclick: move |_| {
                    session.open_proposals(id, proposals_label.clone(), squad);
                },
                "Proposals"
            }
        }
    };
    // Its notes, as icons beside its chips: a note to read, and a warning
    // to act on in its settings, which its buttons open.
    let fee_warning = match &route {
        Ok(route) if route.fee_payer.is_none() => Some(if offline_app {
            "Nothing pays fees for this wallet yet. Pick a hot or offline wallet in its settings."
                .to_string()
        } else {
            "Nothing on this device can pay fees for this wallet. Pick a hot wallet in its settings.".to_string()
        }),
        Ok(_) => None,
        Err(err) => Some(err.to_string()),
    };
    let fee_label = match &route {
        Ok(_) => "Nothing pays its fees",
        Err(_) => "It cannot act",
    };
    let notes = rsx! {
        if wants_nonce {
            NoteTip {
                label: "No nonce account yet",
                text: "This signer has no nonce account yet. It needs one before it can act: the nonce is what stops a signed message from running twice. Create it in this wallet's settings.",
            }
        }
        if let Some(text) = fee_warning {
            NoteTip { label: fee_label, text, tone: NoteTone::Warn }
        }
    };
    let remove = move |_| {
        session.when_unlocked("Unlock the vault to remove a wallet from it.", move || {
            confirm_remove.set(true)
        });
    };
    let status = rsx! {
        // A Vector wallet's account is watched from the card, where only
        // what needs attention shows. The rest is in its settings.
        if let (Some((scheme, key, held_by, held_here)), Some(address)) = (vector, vector_account) {
            div { class: "wallet-status",
                VectorFacts { id, address, scheme, shown_key: key, held_by, held_here }
            }
        }
    };
    let confirm = rsx! {
        crate::ui::wallets::ConfirmRemoveModal {
            open: confirm_remove,
            label: wallet.label.clone(),
            require_label: false,
            lede: if holds_key {
                "This removes the wallet from this device, with the key kept in it, which is deleted. Nothing on chain changes.".to_string()
            } else {
                "This removes the wallet from this device. Nothing on chain changes, and no key is deleted. You can add it again by its address.".to_string()
            },
            on_confirm: move |_| session.remove_wallet(id).is_ok(),
        }
    };
    if let Some(chip) = compact {
        return rsx! {
            crate::ui::wallets::CompactHead {
                chip,
                label: wallet.label.clone(),
                pubkey: wallet.address,
                is_default,
                under_key,
                lamports,
                show_balance: can_send,
                notes,
                buttons: rsx! {
                    if can_send {
                        crate::ui::wallets::WalletSend { send_title, cannot_send, on_send: send }
                    }
                    WalletRowMenu { wallet: dialogs_of, dialogs: true, on_remove: remove }
                },
                {status}
            }
            {confirm}
        };
    }
    rsx! {
        li { class: "wallet-row",
            div { class: "wallet-head wallet-card-head",
                AddressHeader {
                    pubkey: wallet.address,
                    title: wallet.label.clone(),
                    category: Category::Wallet(wallet.class.into()),
                    subtitle: String::new(),
                    short: phone,
                    title_after: rsx! {
                        if let Some(kind) = kind {
                            span { class: "chip kind", "{kind}" }
                        }
                        if is_default {
                            crate::ui::wallets::seeds::DefaultChip {}
                        }
                        if current {
                            CurrentChip {}
                        }
                        {notes}
                    },
                    if phone {
                        if can_send || proposals.is_some() {
                            crate::ui::wallets::WalletFoot {
                                balance: rsx! {
                                    if can_send {
                                        crate::ui::wallets::WalletBalance { lamports, send_title, cannot_send, on_send: send }
                                    }
                                },
                                {buttons.clone()}
                            }
                        }
                    } else if can_send {
                        crate::ui::wallets::WalletBalance { lamports, send_title, cannot_send, on_send: send }
                    }
                }
                div { class: "wallet-end",
                    div { class: "btn-row wallet-side",
                        if !phone {
                            {buttons}
                        }
                        WalletRowMenu { wallet: dialogs_of, dialogs: true, on_remove: remove }
                    }
                }
            }
            {status}
        }
        {confirm}
    }
}

/// What a smart contract wallet is, beside its name: the protocol, and a
/// multisig's threshold. A Vector wallet's scheme is listed with its key.
pub(super) fn kind_chip(kind: &WalletKind) -> Option<String> {
    match kind {
        WalletKind::Squads {
            program,
            members,
            threshold,
            ..
        } => {
            let name = match program {
                SquadsProgram::V4 => "Squads v4",
                SquadsProgram::SmartAccount => "Squads smart account",
            };
            Some(if members.is_empty() {
                name.into()
            } else {
                format!("{name} · {threshold} of {}", members.len())
            })
        }
        WalletKind::Programmatic { .. } if kind.vector_settings().is_some() => {
            Some("Vector".into())
        }
        WalletKind::Programmatic { .. } => Some("Programmatic signer".into()),
        _ => None,
    }
}
