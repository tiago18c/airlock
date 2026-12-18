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
    /// On an account's card: the chips its line leads with, and the row is
    /// one line ([`crate::ui::wallets::WalletLine`]).
    #[props(default)]
    compact: Option<Vec<crate::ui::wallets::seeds::LineChip>>,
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
    // A Vector wallet the chain has no account for yet, and a signer with
    // no nonce account, cannot act. Both say so the same way: a note beside
    // the chips that sends to Settings, where the step is, no balance, and
    // Send where it is, disabled, saying why.
    let reads = try_use_context::<super::vector_row::VectorReads>();
    let uninitialized = is_vector
        && vector_account
            .zip(reads)
            .is_some_and(|(account, reads)| reads.uninitialized(&account));
    let moved = is_vector
        && vector_account
            .zip(reads)
            .is_some_and(|(account, reads)| reads.moved(&account));
    let unusable = is_vector
        && vector_account
            .zip(reads)
            .is_some_and(|(account, reads)| reads.unusable(&account));
    // An account that takes several transactions to create, part way.
    let steps = vector_account
        .zip(reads)
        .and_then(|(account, reads)| reads.steps_left(&account))
        .filter(|_| is_vector);
    let rotating = is_vector
        && vector_account
            .zip(reads)
            .is_some_and(|(account, reads)| reads.rotating(&account));
    let not_set_up = NotSetUp::of(uninitialized, moved, unusable, wants_nonce)
        .map(|not| not.part_way(steps))
        .or(rotating.then_some(NotSetUp::VectorRotating));
    let cannot_send = not_set_up.map(NotSetUp::cannot_send);
    let lamports = lamports.filter(|_| not_set_up.is_none());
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
        if let Some(not_set_up) = not_set_up {
            NoteTip { label: not_set_up.label(), text: not_set_up.note() }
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
    if let Some(chips) = compact {
        return rsx! {
            crate::ui::wallets::WalletLine {
                chips,
                label: wallet.label.clone(),
                pubkey: wallet.address,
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

/// What a wallet still needs on chain before it can act, or why it can no
/// longer act. Its row says it in one way for all: [`Self::note`] as an icon
/// beside its chips, no balance, and Send disabled with
/// [`Self::cannot_send`]. A step to take is in the wallet's Settings, and
/// both sentences say so ([`Self::has_step`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum NotSetUp {
    /// A Vector wallet whose account is not initialized on this cluster.
    VectorAccount,
    /// A Vector wallet whose account takes several transactions to create,
    /// `left` transactions still to come, as planned now.
    VectorPartly { left: usize },
    /// A Vector wallet whose account the program's `Migrate` moved to
    /// another scheme or key, which the wallet does not hold. No step of the
    /// wallet's brings it back.
    VectorMoved,
    /// A Vector wallet whose address holds something no `Initialize` makes
    /// into its account. No step of the wallet's makes it able to act.
    VectorUnusable,
    /// A Vector wallet whose XMSS account is part way through a rotation of
    /// its key: sending the rotation again, from its Settings, finishes it.
    VectorRotating,
    /// A programmatic signer with no nonce account.
    SignerNonce,
}

impl NotSetUp {
    /// `uninitialized`: the chain was read, and has no account for a Vector
    /// wallet. `moved`: it has one, moved to a key the wallet does not
    /// hold. `unusable`: what it has there is no account the wallet can
    /// use. `wants_nonce`: a signer has no nonce account.
    pub(in crate::ui) fn of(
        uninitialized: bool,
        moved: bool,
        unusable: bool,
        wants_nonce: bool,
    ) -> Option<Self> {
        if uninitialized {
            Some(Self::VectorAccount)
        } else if unusable {
            Some(Self::VectorUnusable)
        } else if moved {
            Some(Self::VectorMoved)
        } else if wants_nonce {
            Some(Self::SignerNonce)
        } else {
            None
        }
    }

    /// A Vector account `steps` says is part way created, with how many
    /// transactions are left.
    pub(in crate::ui) fn part_way(self, steps: Option<usize>) -> Self {
        match (self, steps) {
            (Self::VectorAccount, Some(left)) => Self::VectorPartly { left },
            _ => self,
        }
    }

    /// The note's name, for a screen reader.
    pub(in crate::ui) fn label(self) -> &'static str {
        match self {
            Self::VectorAccount => "Not initialized on this cluster",
            Self::VectorPartly { .. } => "Part way created",
            Self::VectorMoved => "Moved to another key",
            Self::VectorUnusable => "Account cannot be used",
            Self::VectorRotating => "Key rotation part way",
            Self::SignerNonce => "No nonce account yet",
        }
    }

    /// There is a step that makes the wallet able to act, in its Settings.
    #[cfg(test)]
    fn has_step(self) -> bool {
        match self {
            Self::VectorAccount
            | Self::VectorPartly { .. }
            | Self::VectorRotating
            | Self::SignerNonce => true,
            Self::VectorMoved | Self::VectorUnusable => false,
        }
    }

    /// The note: what is missing, and where to make it, or why nothing can.
    pub(in crate::ui) fn note(self) -> String {
        match self {
            Self::VectorAccount => {
                "Not initialized on this cluster yet. It can already receive SOL and tokens; initializing keeps what it holds. It cannot send until then. Initialize it in this wallet's settings.".into()
            }
            Self::VectorPartly { left } => format!(
                "Part way created on this cluster: {}. It can already receive SOL and tokens, and keeps what it holds. It cannot send until they have landed. Initialize goes on from there in this wallet's settings.",
                super::still_to_come(left)
            ),
            Self::VectorMoved => {
                "Its account now uses another scheme or key, which this wallet does not hold: it was moved on chain. This wallet can no longer act for it, and what its address holds moves only with that key.".into()
            }
            Self::VectorUnusable => {
                "The account at its address is not one this wallet can use, and Initialize cannot make it one. This wallet can no longer act for it on this cluster.".into()
            }
            Self::VectorRotating => {
                "Its key rotation is part way: the move to its next key landed, and the transaction that gives the account that key has not. It cannot send until then. Finish it in this wallet's settings.".into()
            }
            Self::SignerNonce => {
                "This signer has no nonce account yet. It needs one before it can act: the nonce is what stops a signed message from running twice. Create it in this wallet's settings.".into()
            }
        }
    }

    /// Why Send is disabled.
    pub(in crate::ui) fn cannot_send(self) -> &'static str {
        match self {
            Self::VectorAccount => {
                "This Vector wallet cannot send until its account is initialized on this cluster. Initialize it in this wallet's settings."
            }
            Self::VectorPartly { .. } => {
                "This Vector wallet cannot send until every step that creates its account has landed. Initialize goes on in this wallet's settings."
            }
            Self::VectorMoved => {
                "This Vector wallet cannot send: its account now uses another scheme or key, which this wallet does not hold."
            }
            Self::VectorUnusable => {
                "This Vector wallet cannot send: the account at its address is not one it can use."
            }
            Self::VectorRotating => {
                "This Vector wallet cannot send until its key rotation is finished. Finish it in this wallet's settings."
            }
            Self::SignerNonce => {
                "This signer cannot send until it has a nonce account. Create it in this wallet's settings."
            }
        }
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

#[cfg(test)]
mod tests {
    use super::NotSetUp;

    #[test]
    fn a_wallet_that_cannot_act_says_why_and_where_any_step_is() {
        assert_eq!(NotSetUp::of(false, false, false, false), None);
        assert_eq!(
            NotSetUp::of(true, false, false, false),
            Some(NotSetUp::VectorAccount)
        );
        assert_eq!(
            NotSetUp::of(false, true, false, false),
            Some(NotSetUp::VectorMoved)
        );
        assert_eq!(
            NotSetUp::of(false, false, true, false),
            Some(NotSetUp::VectorUnusable)
        );
        assert_eq!(
            NotSetUp::of(false, false, false, true),
            Some(NotSetUp::SignerNonce)
        );
        // Part way: only an account that is not initialized is.
        let steps = Some(4);
        assert_eq!(
            NotSetUp::VectorAccount.part_way(steps),
            NotSetUp::VectorPartly { left: 4 }
        );
        assert_eq!(
            NotSetUp::VectorAccount.part_way(None),
            NotSetUp::VectorAccount
        );
        assert_eq!(NotSetUp::VectorMoved.part_way(steps), NotSetUp::VectorMoved);
        assert_eq!(
            NotSetUp::VectorUnusable.part_way(steps),
            NotSetUp::VectorUnusable
        );
        assert!(NotSetUp::VectorPartly { left: 4 }
            .note()
            .contains("Part way created on this cluster: at least 4 more transactions finish it."));
        assert!(NotSetUp::VectorPartly { left: 1 }
            .note()
            .contains("at least one more transaction finishes it"));
        for state in [
            NotSetUp::VectorAccount,
            NotSetUp::VectorPartly { left: 4 },
            NotSetUp::VectorMoved,
            NotSetUp::VectorUnusable,
            NotSetUp::SignerNonce,
        ] {
            assert!(state.cannot_send().contains("cannot send"), "{state:?}");
            if state.has_step() {
                // The row has no step of its own: both sentences name
                // Settings, where it is.
                assert!(state.note().ends_with("in this wallet's settings."));
                assert!(state.cannot_send().ends_with("in this wallet's settings."));
                assert!(state.cannot_send().contains("cannot send until"));
            } else {
                // No step brings it back, so neither sentence sends
                // anywhere, and the note says the wallet can no longer act.
                assert!(!state.note().contains("settings"), "{state:?}");
                assert!(!state.cannot_send().contains("settings"), "{state:?}");
                assert!(state.note().contains("can no longer act"), "{state:?}");
            }
        }
    }
}
