//! The two dialogs of a wallet that is not a hot key.
//!
//! Settings holds what can be changed about it (who pays its fees; an
//! offline key's programmatic signer and durable nonce; a
//! multisig's acting member and who approves together with it) and writes
//! nothing until Save. What starts a transaction or adds a wallet (Set up,
//! Create nonce account, a Vector wallet's steps) acts at once. A
//! multisig's Settings also proposes a change to the multisig itself, in a
//! section of its own (see `change_form`), in the online app.
//!
//! Details shows what a smart contract wallet is: its addresses, its
//! members and threshold, and its settings as they are stored. Nothing in
//! it can be changed, but a multisig's configuration can be read again from
//! the chain there, in the online app.

use super::*;
use crate::actions::wallets::{together_candidates, together_choice, TogetherNote, VectorClose};
use crate::ui::{format_sol, AddressPicker, Glyph, Icon, RefreshButton};
use wallet_core::vector::SchemeId;
use wallet_core::AddressKind;
use wallet_flows::vector::CloseAccount;

/// A Vector wallet's scheme, its key as shown, where the key that signs for
/// it is, and whether that is with the wallet on this device.
pub(in crate::ui) fn vector_facts(
    wallet: &WalletSummary,
    wallets: &[WalletSummary],
) -> Option<(SchemeId, String, String, bool)> {
    let settings = wallet.contract.as_ref()?.vector_settings()?;
    let held_by = match settings.authority {
        Authority::Wallet { wallet } => wallets
            .iter()
            .find(|other| other.id == *wallet)
            .map(|other| other.label.clone())
            .unwrap_or_else(|| "A wallet no longer on this device".into()),
        Authority::Held { .. } => "Kept with this wallet, on this device".into(),
        Authority::Outside => "On another device".into(),
    };
    Some((
        settings.scheme,
        settings.scheme.show_key(settings.key),
        held_by,
        matches!(settings.authority, Authority::Held { .. }),
    ))
}

/// The label of the wallet that ends up paying when a wallet leaves the
/// choice to `next`, the next along its chain.
/// The wallet chosen to pay fees, when it is a key's own wallet (SIMD-0759)
/// and `cluster` takes no v2 transaction, with what is said of it: the
/// words Review and Sign refuses with ([`wallet_core::RouteError::PayerNotTaken`]).
pub(in crate::ui) fn payer_not_taken(
    wallets: &[WalletSummary],
    chosen: Option<WalletId>,
    cluster: &wallet_core::Cluster,
) -> Option<(WalletSummary, String)> {
    if cluster.takes_typed_signers() {
        return None;
    }
    let payer = wallets.iter().find(|wallet| Some(wallet.id) == chosen)?;
    let scheme = payer.typed_signer.as_ref()?.scheme;
    let why = wallet_core::RouteError::PayerNotTaken {
        payer: payer.label.clone(),
        scheme: scheme.label(),
    };
    Some((payer.clone(), why.to_string()))
}

fn pays_through(
    session: Session,
    wallets: &[WalletSummary],
    next: Option<WalletId>,
) -> Option<String> {
    let (payer, _) = session.route_of(next?).ok()?.fee_payer?;
    wallets
        .iter()
        .find(|other| other.id == payer)
        .map(|other| other.label.clone())
}

/// What can be changed about a wallet that is not a hot key. The choices
/// are kept here until Save writes them, all at once.
#[component]
pub(in crate::ui) fn WalletSettingsDialog(
    wallet: WalletSummary,
    on_close: EventHandler<()>,
) -> Element {
    let session = use_context::<Session>();
    let wallets = (session.wallets)().summaries.clone();
    let id = wallet.id;
    let pubkey = wallet.address;
    let offline_app = crate::state::use_network().is_none();
    let kind = wallet.contract.clone();
    let is_contract = kind.is_some();
    let is_squads = matches!(kind, Some(WalletKind::Squads { .. }));
    let vector = vector_facts(&wallet, &wallets);
    let is_vector = vector.is_some();
    let authority = kind.as_ref().and_then(WalletKind::signer_authority);
    let signer_nonce = kind.as_ref().and_then(WalletKind::signer_nonce);
    let is_signer = authority.is_some();
    // A durable nonce belongs to the network it was made on. One from
    // before networks were recorded is checked on the chain, online.
    let network = session.cluster().network_key();
    let made_on = wallet.nonce_network.clone();
    let durable_nonce = wallet
        .durable_nonce
        .filter(|_| made_on.as_ref().is_none_or(|made_on| *made_on == network));
    let nonce_elsewhere = wallet
        .durable_nonce
        .and(made_on.clone())
        .filter(|made_on| *made_on != network);
    let mut unplaced_here = use_signal(|| None::<bool>);
    let unplaced = wallet.durable_nonce.filter(|_| made_on.is_none());
    let watched_network = network.clone();
    use_effect(use_reactive!(|(unplaced, pubkey, watched_network)| {
        let _ = &watched_network;
        unplaced_here.set(None);
        let (Some(account), Some(key), false) = (unplaced, pubkey, offline_app) else {
            return;
        };
        spawn(async move {
            unplaced_here.set(crate::actions::wallets::nonce_is_here(session, account, key).await);
        });
    }));
    // Not on this network: as good as none, with Create offered.
    let nonce_missing = unplaced_here() == Some(false);
    let nonce_usable = durable_nonce.is_some() && !nonce_missing;
    let network_words = wallet_core::Cluster::network_words(&network);
    let mut note = use_signal(|| None::<String>);
    // A Vector wallet whose close from here landed: its account's steps
    // (Initialize among them) give way to what the close section says.
    let vector_closed = use_signal(|| false);
    let device = wallet.on_device.zip(wallet.derivation_path.clone());

    // What is stored now.
    let stored_payer = match &kind {
        Some(kind) => kind.fee_payer(),
        None => wallet.fee_payer,
    };
    let (stored_member, members, threshold, stored_with, stored_nonce) = match &kind {
        Some(WalletKind::Squads {
            member_wallet,
            members,
            threshold,
            approves_with,
            approval_nonce,
            ..
        }) => (
            *member_wallet,
            members.clone(),
            *threshold,
            approves_with.clone(),
            *approval_nonce,
        ),
        _ => (None, Vec::new(), 0, Vec::new(), None),
    };

    // What Save would write.
    let mut payer = use_signal(|| stored_payer);
    let mut member = use_signal(|| stored_member);
    let mut with = use_signal(|| stored_with.clone());
    let mut approval_nonce = use_signal(|| stored_nonce);
    let stored_offered = wallet.offered;
    let mut offered = use_signal(|| stored_offered);
    let refill = use_signal(|| wallet.refill_fees);
    let mut error = use_signal(|| None::<String>);
    let mut busy = use_signal(|| false);
    let dirty = payer() != stored_payer
        || member() != stored_member
        || with() != stored_with
        || approval_nonce() != stored_nonce
        || offered() != stored_offered
        || refill() != wallet.refill_fees;

    let save = move |_| {
        error.set(None);
        let (payer, member, with, nonce) = (payer(), member(), with(), approval_nonce());
        let offered = offered();
        let refill = refill();
        session.when_unlocked(CHANGE_WALLET, move || {
            let saved = session
                .update_wallet(id, |kind| {
                    kind.set_fee_payer(payer);
                    kind.set_member_wallet(member);
                    kind.set_approves_with(with);
                    kind.set_approval_nonce(nonce);
                })
                .and_then(|()| session.set_refill_fees(id, refill))
                .and_then(|()| match offered == stored_offered {
                    true => Ok(()),
                    false => session.set_wallet_offered(id, offered),
                });
            match saved {
                Ok(()) => on_close.call(()),
                Err(err) => error.set(Some(err.to_string())),
            }
        });
    };

    // An offline key's programmatic signer: the one this key is the authority of.
    let signer = wallets
        .iter()
        .find(|other| {
            let authority = other
                .contract
                .as_ref()
                .and_then(WalletKind::signer_authority);
            authority.is_some() && authority == pubkey
        })
        .cloned();
    let signer_label = format!("{} signer", wallet.label);
    let add_signer = move |_| {
        error.set(None);
        let Some(authority) = pubkey else {
            return;
        };
        let signer = WalletRecord::programmatic(signer_label.clone(), authority, Some(id));
        session.when_unlocked(
            "Unlock the vault to add the programmatic signer.",
            move || match session.add_contract_wallet(signer) {
                Ok(()) => {
                    crate::actions::network::start_refresh(session);
                    on_close.call(());
                }
                Err(err) => error.set(Some(err.to_string())),
            },
        );
    };
    let create_nonce = move |_| {
        error.set(None);
        session.when_unlocked(CHANGE_WALLET, move || {
            busy.set(true);
            spawn(async move {
                let made = if is_contract {
                    crate::actions::wallets::create_nonce(session, id)
                        .await
                        .map(|()| None)
                } else {
                    crate::actions::wallets::create_durable_nonce(session, id).await
                };
                busy.set(false);
                match made {
                    Ok(None) => on_close.call(()),
                    Ok(Some(said)) => note.set(Some(said)),
                    Err(err) => error.set(Some(err)),
                }
            });
        });
    };

    // Who pays when the choice is left to the next wallet along the chain.
    let next_in_chain = match &kind {
        Some(WalletKind::Squads { .. }) => member(),
        Some(WalletKind::Programmatic {
            authority: Authority::Wallet { wallet },
            ..
        }) => Some(*wallet),
        _ => None,
    };
    let none_payer = if is_squads {
        "The member's own setting"
    } else if is_contract {
        "The authority key"
    } else if wallet.on_device.is_some() {
        "The hardware wallet itself"
    } else {
        "The offline wallet itself"
    };
    let none_payer = match pays_through(session, &wallets, next_in_chain) {
        Some(payer) => format!("{none_payer} · {payer}"),
        None => none_payer.to_string(),
    };
    let cluster = session.cluster();
    let mut payer_options: Vec<WalletSummary> = payers(&wallets, offline_app, &cluster)
        .into_iter()
        .filter(|other| other.id != id)
        .collect();
    // A payer chosen where it could pay, which cannot on this network (a
    // key's own wallet, SIMD-0759), stays listed, to be changed, and says
    // why nothing it pays for can be sent here.
    let payer_not_taken = payer_not_taken(&wallets, payer(), &cluster);
    if let Some((kept, _)) = &payer_not_taken {
        if !payer_options.iter().any(|other| other.id == kept.id) {
            payer_options.push(kept.clone());
        }
    }
    let payer_not_taken = payer_not_taken.map(|(_, why)| why);

    // A multisig's approvers, from the choices as they stand. One ticked
    // before the chain said it is not a member stays listed, to be unticked.
    let mut together_options = together_candidates(&wallets, member(), &members);
    for kept in with() {
        if !together_options.iter().any(|other| other.id == kept) {
            if let Some(other) = wallets.iter().find(|other| other.id == kept) {
                together_options.push(other.clone());
            }
        }
    }
    // Chosen wallets that, as the chain last said, are not members.
    let not_member = |id: WalletId| {
        !members.is_empty()
            && wallets
                .iter()
                .find(|other| other.id == id)
                .and_then(|other| other.address)
                .is_none_or(|address| !members.contains(&address))
    };
    let acting_outside = member()
        .filter(|id| not_member(*id))
        .and_then(|id| wallets.iter().find(|other| other.id == id))
        .map(|other| other.label.clone());
    let together_outside: Vec<String> = with()
        .into_iter()
        .filter(|id| not_member(*id))
        .filter_map(|id| wallets.iter().find(|other| other.id == id))
        .map(|other| other.label.clone())
        .collect();
    let together = together_choice(&wallets, member(), &with(), approval_nonce());
    let nonce_accounts: Vec<_> = (session.book)()
        .iter()
        .filter(|entry| entry.kind == AddressKind::NonceAccount)
        .cloned()
        .collect();
    let mut nonce_options: Vec<Pubkey> = nonce_accounts.iter().map(|entry| entry.pubkey).collect();
    if let Some(kept) = approval_nonce().filter(|kept| !nonce_options.contains(kept)) {
        nonce_options.push(kept);
    }

    rsx! {
        // A click outside closes it, unless that would drop a choice.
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
                    div { class: "settings-grid",
                        WalletPicker {
                            label: "Pays fees",
                            options: payer_options,
                            selected: payer(),
                            none_label: none_payer,
                            on_change: move |choice| payer.set(choice),
                        }
                        if let Some(why) = payer_not_taken {
                            p { class: "note payer-not-taken", role: "status", "{why}" }
                        }
                        if is_squads {
                            WalletPicker {
                                label: "Proposes and votes as",
                                options: member_candidates(&wallets),
                                selected: member(),
                                none_label: "Choose a wallet",
                                on_change: move |choice: Option<WalletId>| {
                                    member.set(choice);
                                    with.with_mut(|with| with.retain(|other| Some(*other) != choice));
                                },
                            }
                        }
                        if let Some((vendor, path)) = device {
                            div { class: "setting-row",
                                span { class: "setting-label", "{vendor.label()}" }
                                div { class: "setting-value",
                                    code { class: "mono", "{path}" }
                                }
                            }
                        }
                        if !is_contract {
                            div { class: "setting-row",
                                span { class: "setting-label", "Programmatic signer" }
                                div { class: "setting-value",
                                    match signer.clone() {
                                        Some(signer) => rsx! {
                                            if let Some(address) = signer.address {
                                                Address { pubkey: address }
                                            } else {
                                                span { "{signer.label}" }
                                            }
                                        },
                                        None => rsx! {
                                            button { class: "sm",
                                                title: "Add the programmatic signer this key is the authority of. It is listed under Smart contract wallets.",
                                                onclick: add_signer,
                                                "Set up"
                                            }
                                        },
                                    }
                                }
                            }
                            div { class: "setting-row",
                                span { class: "setting-label", "Durable nonce" }
                                div { class: "setting-value",
                                    match durable_nonce.filter(|_| !nonce_missing) {
                                        Some(account) => rsx! {
                                            Address { pubkey: account }
                                        },
                                        None => rsx! {
                                            button { class: "sm",
                                                title: "Create a nonce account on {network_words}, controlled by this key and paid by the fee payer saved for it. What this key signs for itself there then lives on it.",
                                                disabled: busy(),
                                                onclick: create_nonce,
                                                if busy() { "Preparing…" } else { "Create nonce account" }
                                            }
                                        },
                                    }
                                }
                            }
                        }
                        if is_signer && !is_vector && signer_nonce.is_none() {
                            div { class: "setting-row",
                                span { class: "setting-label", "Nonce account" }
                                div { class: "setting-value",
                                    button { class: "sm",
                                        title: "Create the nonce account this signer needs before it can act",
                                        disabled: busy(),
                                        onclick: create_nonce,
                                        if busy() { "Preparing…" } else { "Create nonce account" }
                                    }
                                }
                            }
                        }
                    }
                    if !is_contract { FeeRefillTick { checked: refill } }
                    OfferSetting { offered: offered(), on_change: move |on| offered.set(on) }
                    if !is_contract {
                        if let Some(made_on) = nonce_elsewhere.clone() {
                            p { class: "warn",
                                "Its durable nonce is on {wallet_core::Cluster::network_words(&made_on)}, not on {network_words}, so what this key signs here lives on a recent blockhash. Create nonce account makes one for {network_words}."
                            }
                        } else if nonce_missing {
                            p { class: "warn",
                                "Its durable nonce account is not on {network_words}: it was made on another network. Create nonce account makes one here."
                            }
                        }
                    }
                    if let Some(said) = note() {
                        p { class: "note", role: "status", "{said}" }
                    }
                    if !is_contract && nonce_usable {
                        p { class: "hint",
                            "A transaction this key signs for itself lives on the durable nonce, so it stays valid however long the trip to the other device, or the confirmation on it, takes. One transaction at a time: the first to land voids any other made on the same nonce."
                        }
                    }
                    if is_squads && members.is_empty() {
                        p { class: "note", "Members were not read from the chain yet, so the member choice is not checked." }
                    }
                    if let Some(label) = acting_outside {
                        p { class: "warn",
                            "{label} is not a member of this multisig on {network_words}, so it cannot propose or vote for it."
                        }
                    }
                    if is_squads && member().is_some() && !together_options.is_empty() {
                        div { class: "stack approves-together",
                            WalletChecklist {
                                label: "Approves together with",
                                hint: "A ticked wallet votes with the acting member, so a proposal they can finish together is approved and executed in one transaction.",
                                options: together_options,
                                selected: with(),
                                on_change: move |chosen: Vec<WalletId>| with.set(chosen),
                            }
                            match together_outside.as_slice() {
                                [] => rsx! {},
                                [one] => rsx! { p { class: "warn", "{one} is not a member of this multisig on {network_words}, so it does not vote." } },
                                _ => rsx! { p { class: "warn", "{together_outside.join(\", \")} are not members of this multisig on {network_words}, so they do not vote." } },
                            }
                            if together.members > 1 {
                                p { class: "hint",
                                    "{together.members} members approve together."
                                    if threshold > 0 {
                                        " This multisig needs {threshold}."
                                    }
                                    " A proposal that still needs more than one of their votes can be approved by all of them and executed in one transaction."
                                }
                            }
                            if together.wants_nonce {
                                AddressSelect {
                                    label: "Durable nonce for approving together".to_string(),
                                    options: nonce_options,
                                    selected: approval_nonce(),
                                    none_label: "No durable nonce".to_string(),
                                    on_change: move |picked| approval_nonce.set(picked),
                                }
                                p { class: "hint",
                                    "An offline wallet signs the transaction itself, so a combined approval it votes in uses a durable nonce. Its authority has to be the fee payer or one of the wallets that sign."
                                    if nonce_accounts.is_empty() {
                                        " There is no nonce account in the address book. Create one in Build first."
                                    }
                                }
                            }
                            for note in together.notes.iter().copied() {
                                p { class: "note", key: "{note:?}",
                                    match note {
                                        TogetherNote::NoSignerNonce => "None of the programmatic signers chosen has a nonce account. One of them needs one before they can approve together.",
                                        TogetherNote::OfflineWithoutNonce => "No durable nonce is picked, so the offline wallets are left out of combined approvals until one is.",
                                        TogetherNote::OfflineBesideProgrammatic => "An offline wallet and a programmatic signer cannot vote in the same transaction, so a proposal that needs both gets no combined approval.",
                                    }
                                }
                            }
                        }
                    }
                    if let (Some((scheme, key, held_by, held_here)), Some(address), false) = (vector, kind.as_ref().and_then(WalletKind::vector_account), vector_closed()) {
                        h4 { class: "eyebrow", "Account on chain" }
                        VectorFacts { id, address, scheme, shown_key: key, held_by, held_here, state_only: true }
                    }
                    if is_squads {
                        ChangeSection { id, on_done: move |_| on_close.call(()) }
                    }
                    if is_vector && !offline_app && !vector_closed() {
                        VectorMigrateSection { wallet: wallet.clone(), on_done: move |_| on_close.call(()) }
                    }
                    if is_vector && !offline_app {
                        VectorCloseSection { wallet: wallet.clone(), closed: vector_closed, on_done: move |_| on_close.call(()) }
                    }
                    if let Some(err) = error() {
                        p { class: "error", "{err}" }
                    }
                    div { class: "btn-row",
                        if dirty {
                            span { class: "muted wallet-dialog-unsaved", "Not saved yet" }
                        }
                        button { class: "ghost",
                            r#type: "button",
                            title: if dirty { "Close without saving these choices" } else { "" },
                            onclick: move |_| on_close.call(()),
                            "Cancel"
                        }
                        button { class: "primary",
                            r#type: "button",
                            disabled: !dirty,
                            title: if dirty { "Write these choices to the vault" } else { "Nothing has been changed" },
                            onclick: save,
                            "Save"
                        }
                    }
                }
            }
        }
    }
}

/// What a Vector wallet's Settings offer for closing it, from what was read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct CloseOffer {
    /// The section is shown at all. A wallet whose account was never
    /// created here keeps the Settings it had, with no close.
    shown: bool,
    /// What the wallet's address still holds, one item each.
    held: Vec<String>,
    /// Move everything out is offered, and is the main action.
    move_out: bool,
    /// Close can be pressed.
    close: bool,
    /// Why Close cannot be pressed, in the flow's words.
    refusal: Option<String>,
    /// The account is gone after a close from here: Remove wallet.
    remove: bool,
}

/// "1 token account", "2 token accounts".
fn counted(count: usize, what: &str) -> String {
    if count == 1 {
        format!("1 {what}")
    } else {
        format!("{count} {what}s")
    }
}

fn close_offer(read: &VectorClose) -> CloseOffer {
    match read {
        VectorClose::Absent => CloseOffer::default(),
        VectorClose::Closed(_) => CloseOffer {
            shown: true,
            remove: true,
            ..CloseOffer::default()
        },
        VectorClose::Ready(ready) => {
            let mut held = Vec::new();
            if ready.lamports > 0 {
                held.push(format_sol(ready.lamports));
            }
            if !ready.tokens.is_empty() {
                held.push(counted(ready.tokens.len(), "token account"));
            }
            if !ready.stakes.is_empty() {
                held.push(counted(ready.stakes.len(), "stake account"));
            }
            if !ready.nonces.is_empty() {
                held.push(counted(ready.nonces.len(), "nonce account"));
            }
            let refusal = ready.refusal();
            CloseOffer {
                shown: true,
                move_out: !held.is_empty(),
                close: refusal.is_none(),
                refusal,
                held,
                remove: false,
            }
        }
    }
}

/// What the account of a Vector wallet is, for a close, in words.
fn account_words(state: CloseAccount) -> String {
    match state {
        CloseAccount::Missing => "Not on this cluster".into(),
        CloseAccount::Unfinished => {
            "Still being created: Initialize finishes it, and then it can be closed".into()
        }
        CloseAccount::Other => "Not this wallet's account, so it cannot be closed".into(),
        CloseAccount::Migrated {
            was,
            now: Some(now),
        } => format!(
            "Moved to {} this wallet does not hold, so it cannot close it",
            now.key_after(was)
        ),
        CloseAccount::Migrated { now: None, .. } => {
            "Moved to a key of a scheme this build does not know, so it cannot close it".into()
        }
        CloseAccount::CreatedNow { .. } => "Created just now: it can be closed in a moment".into(),
        CloseAccount::Open { rent } => {
            format!("Can be closed: {} of rent comes back", format_sol(rent))
        }
    }
}

/// Closing a Vector wallet's account for its rent, in its Settings: what
/// its address still holds, Move everything out while anything does, and
/// Close once nothing does. Read when the dialog opens and on Refresh.
#[component]
fn VectorCloseSection(
    wallet: WalletSummary,
    /// Set once the account is known to be closed from here.
    closed: Signal<bool>,
    on_done: EventHandler<()>,
) -> Element {
    let mut closed = closed;
    let session = use_context::<Session>();
    let id = wallet.id;
    let account = wallet
        .contract
        .as_ref()
        .and_then(WalletKind::vector_account);
    let settings = wallet
        .contract
        .as_ref()
        .and_then(WalletKind::vector_settings);
    let stateful = settings.is_some_and(|settings| match settings.scheme {
        SchemeId::Xmss => true,
        SchemeId::Ed25519 | SchemeId::Falcon512 | SchemeId::MlDsa44 | SchemeId::Mayo2 => false,
    });
    let held_here =
        settings.is_some_and(|settings| matches!(settings.authority, Authority::Held { .. }));
    // The wallet list's last read: an account it found missing shows no
    // section while this one reads.
    let listed_missing = try_use_context::<super::vector_row::VectorReads>()
        .zip(account)
        .is_some_and(|(reads, account)| reads.uninitialized(&account));
    let mut read = use_signal(|| None::<Result<VectorClose, String>>);
    let mut reading = use_signal(|| false);
    let mut turn = use_signal(|| 0u32);
    use_effect(move || {
        let asked = turn();
        reading.set(true);
        spawn(async move {
            let said = crate::actions::wallets::vector_close_state(session, id).await;
            // An answer to an older Refresh is dropped.
            if *turn.peek() == asked {
                closed.set(matches!(said, Ok(VectorClose::Closed(_))));
                read.set(Some(said));
                reading.set(false);
            }
        });
    });
    // A close from here of a wallet of an account notes its kind as closed,
    // once the answer is on screen: an effect runs after the render that
    // shows it. Noting it gives every screen that reads the wallets a new
    // list to render, which with some keys takes seconds; inside the read,
    // that render came before the answer did. It runs again when the vault
    // is unlocked.
    use_effect(move || {
        if matches!(&*read.read(), Some(Ok(VectorClose::Closed(_)))) {
            crate::actions::wallets::note_closed(session, id);
        }
    });
    let mut closing = use_signal(|| false);
    let mut receiver = use_signal(|| crate::actions::wallets::close_receiver(session, id));
    let reset = use_signal(|| 0u64);
    let mut busy = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    let mut confirm_remove = use_signal(|| false);

    let refresh = move |_| {
        error.set(None);
        turn += 1;
    };
    let move_out = move |_| {
        on_done.call(());
        // Migrate opens on a move that is under way before the wallet it is
        // asked for. One of another wallet whose step was left on the Sign
        // screen gives way, so this wallet is the source. One that waits on
        // a multisig's approvals is kept: dropping it could propose twice.
        let mut run = session.forms.migrate.run;
        let other = run
            .peek()
            .as_ref()
            .is_some_and(|kept| kept.from != id && !kept.waiting);
        if other {
            run.set(None);
        }
        session.open_migrate(Some(id));
    };
    let build = move |_| {
        error.set(None);
        let Some(to) = receiver() else {
            error.set(Some("Choose where the rent goes.".into()));
            return;
        };
        session.when_unlocked(CHANGE_WALLET, move || {
            busy.set(true);
            spawn(async move {
                let made = crate::actions::wallets::close_vector(session, id, to).await;
                busy.set(false);
                match made {
                    Ok(()) => on_done.call(()),
                    Err(why) => error.set(Some(why)),
                }
            });
        });
    };

    let state = read();
    let offer = match &state {
        Some(Ok(state)) => close_offer(state),
        Some(Err(_)) => CloseOffer {
            shown: true,
            ..CloseOffer::default()
        },
        None => CloseOffer {
            shown: !listed_missing,
            ..CloseOffer::default()
        },
    };
    if !offer.shown {
        return rsx! {};
    }
    let refresh_button = rsx! {
        RefreshButton {
            class: "ghost",
            labelled: true,
            busy: reading(),
            busy_text: "Reading…",
            title: "Read the account and what the wallet's address holds again",
            onclick: refresh,
        }
    };

    rsx! {
        section { class: "vector-close", aria_label: "Close this wallet",
            h4 { class: "eyebrow", "Close this wallet" }
            match state {
                None => rsx! {
                    p { class: "muted", role: "status", "Reading the account and what the wallet still holds…" }
                },
                Some(Err(why)) => rsx! {
                    p { class: "warn", role: "status", "Could not read it: {why}" }
                    div { class: "btn-row", {refresh_button} }
                },
                Some(Ok(VectorClose::Absent)) => rsx! {},
                Some(Ok(VectorClose::Closed(signature))) => rsx! {
                    p { class: "note", role: "status",
                        "Its account is closed, and the rent went where the close sent it. Nothing can sign as this wallet's address until the account is created again."
                    }
                    p { class: "hint", "The wallet can go from this device now." }
                    div { class: "btn-row",
                        {refresh_button}
                        button { class: "ghost",
                            r#type: "button",
                            title: "The close, on the History screen",
                            onclick: move |_| {
                                on_done.call(());
                                session.open_in_history(signature);
                            },
                            "View the close"
                        }
                        button { class: "danger",
                            r#type: "button",
                            onclick: move |_| confirm_remove.set(true),
                            "Remove wallet"
                        }
                    }
                },
                Some(Ok(VectorClose::Ready(ready))) => rsx! {
                    p { class: "hint",
                        "Closing removes the account and gives its rent back. Move out everything the wallet holds first: once the account is closed, nothing can move it."
                    }
                    div { class: "settings-grid",
                        div { class: "setting-row",
                            span { class: "setting-label", "Account" }
                            div { class: "setting-value", span { "{account_words(ready.state)}" } }
                        }
                        div { class: "setting-row",
                            span { class: "setting-label", "Still holds" }
                            div { class: "setting-value",
                                if offer.held.is_empty() && ready.stakes_unread.is_none() {
                                    span { "Nothing" }
                                } else if offer.held.is_empty() {
                                    span { class: "muted", "Nothing the node could list" }
                                } else {
                                    span { "{offer.held.join(\", \")}" }
                                }
                            }
                        }
                    }
                    if ready.stakes_unread.is_some() {
                        p { class: "warn", "The node could not list the wallet's stake accounts, so nothing says it has none. Refresh, or change the node in Settings." }
                    }
                    if ready.nonces_unread.is_some() {
                        p { class: "hint", "The node does not list nonce accounts. Any this wallet controls are not shown here." }
                    }
                    if let Some(why) = offer.refusal.clone().filter(|_| !offer.move_out) {
                        p { class: "note", "{why}" }
                    }
                    if closing() && offer.close {
                        div { class: "stack vector-close-confirm",
                            AddressPicker {
                                label: "Rent goes to".to_string(),
                                selected: receiver(),
                                on_change: move |to| receiver.set(to),
                                reset,
                            }
                            p { class: "warn",
                                "Closing removes the Vector account {ready.account} and sends its rent to the address above. Nothing can sign as this wallet's address until the account is created again, so whatever is sent there in the meantime stays there."
                            }
                            if stateful {
                                p { class: "warn",
                                    "Created again, the account starts over at its first key. This device's count of the leaves this key has used is what keeps a new account from signing with one again: it stays on this device, even when the wallet is removed."
                                }
                            }
                        }
                    }
                    div { class: "btn-row",
                        {refresh_button}
                        if offer.move_out {
                            button { class: "primary",
                                r#type: "button",
                                title: "Open Migrate wallet with this wallet as the source",
                                onclick: move_out,
                                "Move everything out"
                            }
                        }
                        if closing() && offer.close {
                            button { class: "ghost",
                                r#type: "button",
                                onclick: move |_| closing.set(false),
                                "Keep it"
                            }
                            button { class: "danger solid",
                                r#type: "button",
                                disabled: busy() || receiver().is_none(),
                                onclick: build,
                                if busy() { "Preparing…" } else { "Close and sign" }
                            }
                        } else {
                            button { class: if offer.move_out { "ghost" } else { "danger" },
                                r#type: "button",
                                disabled: !offer.close,
                                title: offer.refusal.clone().unwrap_or_else(|| "Choose where the rent goes, then sign the close".into()),
                                onclick: move |_| {
                                    error.set(None);
                                    closing.set(true);
                                },
                                "Close"
                            }
                        }
                    }
                },
            }
            if let Some(why) = error() {
                p { class: "error", role: "alert", "{why}" }
            }
        }
        crate::ui::wallets::ConfirmRemoveModal {
            open: confirm_remove,
            label: wallet.label.clone(),
            require_label: false,
            lede: if held_here {
                "This removes the wallet from this device, with the key kept in it, which is deleted. Its account is closed already. This device keeps its count of the leaves the key used.".to_string()
            } else {
                "This removes the wallet from this device. Its account is closed already, and no key is deleted.".to_string()
            },
            on_confirm: move |_| {
                let removed = session.remove_wallet(id).is_ok();
                if removed {
                    on_done.call(());
                }
                removed
            },
        }
    }
}

/// One fact of the Details dialog: its name and what it is.
#[component]
fn Fact(name: &'static str, children: Element) -> Element {
    rsx! {
        div { class: "setting-row",
            span { class: "setting-label", "{name}" }
            div { class: "setting-value", {children} }
        }
    }
}

/// The heading of a group of facts in the Details dialog, on a phone, where
/// the facts are one long column: what the wallet is and where it lives,
/// who is in it, and how this device uses it. A wider screen has room to
/// show them all at a glance, and no headings.
#[component]
fn FactGroup(name: &'static str) -> Element {
    let phone = app_ui_kit::ui::use_phone_layout();
    rsx! {
        if phone {
            h4 { class: "eyebrow wallet-facts-group", "{name}" }
        }
    }
}

/// A wallet of this device named in the Details dialog. On a phone it is
/// drawn as a wallet row, icon, name, short address and copy, as the
/// members are, so a wallet looks the same wherever the dialog names it.
/// A wider screen names it.
///
/// `outside` marks a wallet that is not a member of the multisig it is
/// named for, as the chain last said.
#[component]
fn FactWallet(id: WalletId, #[props(default)] outside: bool) -> Element {
    let session = use_context::<Session>();
    let phone = app_ui_kit::ui::use_phone_layout();
    let found = (session.wallets)()
        .summaries
        .iter()
        .find(|other| other.id == id)
        .map(|other| (other.label.clone(), other.address));
    let mark = rsx! {
        if outside {
            span { class: "chip warn", "not a member" }
        }
    };
    match found {
        Some((_, Some(pubkey))) if phone => rsx! {
            AddressRow { pubkey, {mark} }
        },
        Some((label, _)) => rsx! {
            span { "{label}" }
            {mark}
        },
        None => rsx! { span { "A wallet no longer on this device" } },
    }
}

/// Why the vault has to be open to read a multisig again by hand.
const KEEP_READING: &str = "Unlock the vault to keep what is read of this multisig.";

/// What a smart contract wallet is and how it is set up, to read. Nothing
/// here can be changed: Settings does that.
#[component]
pub(in crate::ui) fn WalletDetailsDialog(
    wallet: WalletSummary,
    on_close: EventHandler<()>,
    /// Close this and open the wallet's Settings.
    on_settings: EventHandler<()>,
) -> Element {
    let session = use_context::<Session>();
    let wallets = (session.wallets)().summaries.clone();
    // As the vault has it now: a refresh shows here without reopening.
    let wallet = wallets
        .iter()
        .find(|other| other.id == wallet.id)
        .cloned()
        .unwrap_or(wallet);
    let id = wallet.id;
    let online = crate::state::use_network().is_some();
    let mut reading = use_signal(|| false);
    let mut read_said = use_signal(|| None::<Result<String, String>>);
    let read_again = move |_| {
        read_said.set(None);
        session.when_unlocked(KEEP_READING, move || {
            reading.set(true);
            spawn(async move {
                let said = crate::actions::squads::refresh_by_hand(session, id).await;
                reading.set(false);
                read_said.set(Some(said));
            });
        });
    };
    let address_of = |id: WalletId| {
        wallets
            .iter()
            .find(|other| other.id == id)
            .and_then(|other| other.address)
    };
    let label_of = |id: WalletId| {
        wallets
            .iter()
            .find(|other| other.id == id)
            .map(|other| other.label.clone())
            .unwrap_or_else(|| "A wallet no longer on this device".to_string())
    };
    let pays = session
        .route_of(wallet.id)
        .ok()
        .and_then(|route| route.fee_payer)
        .map(|(payer, _)| payer);
    let kind = wallet.contract.clone();
    let vector = vector_facts(&wallet, &wallets);
    // The wallet that signs for a Vector account, where it is one of this
    // device's wallets.
    let vector_signer = kind
        .as_ref()
        .and_then(WalletKind::vector_settings)
        .and_then(|settings| match settings.authority {
            Authority::Wallet { wallet } => Some(*wallet),
            Authority::Held { .. } | Authority::Outside => None,
        });
    let authority = kind.as_ref().and_then(WalletKind::signer_authority);
    let signer_nonce = kind.as_ref().and_then(WalletKind::signer_nonce);
    let kind_name = kind.as_ref().and_then(kind_chip);
    let squad_members = kind
        .as_ref()
        .map(WalletKind::squad_members)
        .unwrap_or_default();
    // A wallet of this device chosen for a multisig that, as the chain last
    // said, is not one of its members. Unknown until the members are read.
    let outside = |id: WalletId| {
        !squad_members.is_empty()
            && address_of(id)
                .is_none_or(|address| !squad_members.iter().any(|(member, _)| *member == address))
    };
    let acting_outside = match &kind {
        Some(WalletKind::Squads {
            member_wallet: Some(member),
            ..
        }) => outside(*member).then(|| label_of(*member)),
        _ => None,
    };
    let together_outside = match &kind {
        Some(WalletKind::Squads { approves_with, .. }) => {
            approves_with.iter().any(|other| outside(*other))
        }
        _ => false,
    };
    let network_words = wallet_core::Cluster::network_words(&session.cluster().network_key());
    // A phone has no room for a name and a whole address on one line: it
    // shortens the address, as the Members rows do, and copy still copies
    // all of it.
    let phone = app_ui_kit::ui::use_phone_layout();

    rsx! {
        div { class: "modal-backdrop", onclick: move |_| on_close.call(()),
            div {
                class: "modal wide wallet-dialog-modal wallet-facts-modal",
                role: "dialog",
                aria_modal: "true",
                aria_label: "Details of {wallet.label}",
                onclick: move |evt| evt.stop_propagation(),
                div { class: "stack wallet-dialog",
                    h3 { class: "wallet-details-title",
                        "{wallet.label}"
                        span { class: "muted", "Details" }
                    }
                    div { class: "settings-grid wallet-facts",
                        FactGroup { name: "What it is" }
                        if let Some(kind_name) = kind_name {
                            Fact { name: "Kind", span { "{kind_name}" } }
                        }
                        match kind.clone() {
                            Some(WalletKind::Squads {
                                program,
                                multisig,
                                vault,
                                members,
                                threshold,
                                time_lock,
                                config_authority,
                                rent_collector,
                                member_wallet,
                                approves_with,
                                approval_nonce,
                                ..
                            }) => rsx! {
                                Fact { name: "Vault", AddressRow { pubkey: vault, full: !phone } }
                                Fact { name: "Multisig account", AddressRow { pubkey: multisig, full: !phone } }
                                Fact { name: "Program", AddressRow { pubkey: program.program_id(), full: !phone } }
                                FactGroup { name: "Who is in it" }
                                Fact { name: "Threshold",
                                    if members.is_empty() {
                                        span { class: "muted", "Not read from the chain yet" }
                                    } else {
                                        span { "{threshold} of {members.len()} members" }
                                    }
                                }
                                if !members.is_empty() {
                                    Fact { name: "Members",
                                        ul { class: "wallet-fact-list",
                                            for (member, permissions) in squad_members.clone() {
                                                li { key: "{member}",
                                                    AddressRow { pubkey: member,
                                                        if let Some(may) = permissions.filter(|may| *may != wallet_core::squads::PERMISSION_ALL) {
                                                            span { class: "chip",
                                                                title: "What the program lets this member do in the multisig",
                                                                "may {wallet_core::squads::permission_words(may)}"
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    Fact { name: "Time lock",
                                        if time_lock == 0 {
                                            span { "None" }
                                        } else {
                                            span { "{wallet_core::squads::time_lock_words(time_lock)} between approval and execution" }
                                        }
                                    }
                                }
                                if let Some(authority) = config_authority {
                                    Fact {
                                        name: match program {
                                            SquadsProgram::V4 => "Config authority",
                                            SquadsProgram::SmartAccount => "Settings authority",
                                        },
                                        AddressRow { pubkey: authority }
                                    }
                                }
                                if let Some(collector) = rent_collector {
                                    Fact { name: "Rent of closed accounts goes to", AddressRow { pubkey: collector } }
                                }
                                FactGroup { name: "On this device" }
                                Fact { name: "Proposes and votes as",
                                    match member_wallet {
                                        Some(member) => rsx! { FactWallet { id: member, outside: outside(member) } },
                                        None => rsx! { span { class: "muted", "No wallet chosen" } },
                                    }
                                }
                                Fact { name: "Approves together with",
                                    if approves_with.is_empty() {
                                        span { class: "muted", "No one" }
                                    } else if phone {
                                        ul { class: "wallet-fact-list",
                                            for other in approves_with {
                                                li { key: "{other}", FactWallet { id: other, outside: outside(other) } }
                                            }
                                        }
                                    } else {
                                        span {
                                            {approves_with.iter().map(|other| label_of(*other)).collect::<Vec<_>>().join(", ")}
                                        }
                                        for other in approves_with.iter().copied().filter(|other| outside(*other)) {
                                            span { key: "{other}", class: "chip warn", "{label_of(other)}: not a member" }
                                        }
                                    }
                                }
                                if let Some(nonce) = approval_nonce {
                                    Fact { name: "Nonce for approving together", AddressRow { pubkey: nonce } }
                                }
                            },
                            _ => rsx! {
                                if let Some(address) = wallet.address {
                                    Fact { name: "Address", AddressRow { pubkey: address, full: !phone } }
                                }
                                if let Some(authority) = authority {
                                    Fact { name: "Authority key", AddressRow { pubkey: authority, full: !phone } }
                                    Fact { name: "Nonce account",
                                        match signer_nonce {
                                            Some(nonce) => rsx! { AddressRow { pubkey: nonce, full: !phone } },
                                            None => rsx! { span { class: "muted", "None yet" } },
                                        }
                                    }
                                }
                                if let Some((scheme, key, held_by, _)) = vector.clone() {
                                    Fact { name: "Scheme", span { "{scheme.label()}" } }
                                    Fact { name: super::vector_row::key_fact_name(scheme), code { class: "mono key-hash-text", title: "{scheme.shown_key_is()}", "{key}" } }
                                    FactGroup { name: "On this device" }
                                    Fact { name: "Signs with",
                                        match vector_signer {
                                            Some(signer) => rsx! { FactWallet { id: signer } },
                                            None => rsx! { span { "{held_by}" } },
                                        }
                                    }
                                } else {
                                    FactGroup { name: "On this device" }
                                }
                            },
                        }
                        Fact { name: "Pays fees",
                            match pays {
                                Some(payer) => rsx! { FactWallet { id: payer } },
                                None => rsx! { span { class: "muted", "Nothing on this device" } },
                            }
                        }
                    }
                    if let Some(label) = acting_outside {
                        p { class: "warn",
                            "{label} is not a member of this multisig on {network_words}, so it cannot propose or vote for it. Choose a member in Settings."
                        }
                    }
                    if together_outside {
                        p { class: "hint", "A wallet marked here is not a member of this multisig on this cluster, so it does not vote." }
                    }
                    match read_said() {
                        Some(Ok(said)) => rsx! { p { class: "note", role: "status", "{said}" } },
                        Some(Err(why)) => rsx! { p { class: "warn", role: "status", "{why}" } },
                        None => rsx! {},
                    }
                    div { class: "btn-row",
                        if online && kind.as_ref().and_then(WalletKind::squad).is_some() {
                            RefreshButton {
                                class: "ghost",
                                labelled: true,
                                busy: reading(),
                                busy_text: "Reading…",
                                title: "Read its members, threshold and settings again from the chain",
                                onclick: read_again,
                            }
                        }
                        button { class: "ghost",
                            r#type: "button",
                            onclick: move |_| on_close.call(()),
                            "Close"
                        }
                        button {
                            r#type: "button",
                            title: "Change who pays its fees and how it signs",
                            onclick: move |_| on_settings.call(()),
                            Icon { glyph: Glyph::Gear }
                            "Change in Settings"
                        }
                    }
                }
            }
        }
    }
}

/// What a wallet's Settings button says it holds. A hot key's hold only
/// whether the fees it pays are refilled and whether it is offered.
pub(in crate::ui) fn settings_title(wallet: &WalletSummary) -> &'static str {
    match wallet.class {
        WalletClass::Hot => {
            "Settings: whether the fees it pays are refilled, and whether it is offered"
        }
        WalletClass::Hardware | WalletClass::SmartContract | WalletClass::Offline => {
            "Settings: who pays its fees, how it signs, and whether it is offered"
        }
    }
}

/// The two icon buttons that open a wallet's dialogs: an "i" in a circle for
/// Details, on a smart contract wallet, and a wheel for Settings. A phone
/// lists both in the card's sheet of actions instead: see [`WalletRowMenu`].
#[component]
pub(in crate::ui) fn WalletDialogButtons(wallet: WalletSummary) -> Element {
    let mut settings_open = use_signal(|| false);
    let mut details_open = use_signal(|| false);
    let has_details = wallet.contract.is_some();
    rsx! {
        if has_details {
            button { class: "icon-btn sm wallet-dialog-btn",
                title: "Details: its addresses, members and how it is set up",
                aria_label: "Details of {wallet.label}",
                aria_haspopup: "dialog",
                onclick: move |_| details_open.set(true),
                Icon { glyph: Glyph::Info }
            }
        }
        button { class: "icon-btn sm wallet-dialog-btn",
            title: settings_title(&wallet),
            aria_label: "Settings of {wallet.label}",
            aria_haspopup: "dialog",
            onclick: move |_| settings_open.set(true),
            Icon { glyph: Glyph::Gear }
        }
        WalletDialogs { wallet: wallet.clone(), settings_open, details_open }
    }
}

/// A wallet's Details and Settings dialogs, each shown while its signal is
/// true, for whatever opens them: [`WalletDialogButtons`], or a card's sheet
/// of actions on a phone. Details hands over to Settings.
#[component]
pub(in crate::ui) fn WalletDialogs(
    wallet: WalletSummary,
    settings_open: Signal<bool>,
    details_open: Signal<bool>,
) -> Element {
    let mut settings_open = settings_open;
    let mut details_open = details_open;
    rsx! {
        if details_open() {
            WalletDetailsDialog {
                wallet: wallet.clone(),
                on_close: move |_| details_open.set(false),
                on_settings: move |_| {
                    details_open.set(false);
                    settings_open.set(true);
                },
            }
        }
        if settings_open() {
            if wallet.class == WalletClass::Hot {
                KeySettingsDialog { wallet: wallet.clone(), on_close: move |_| settings_open.set(false) }
            } else {
                WalletSettingsDialog { wallet: wallet.clone(), on_close: move |_| settings_open.set(false) }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wallet_flows::vector::CloseReady;

    fn ready(state: CloseAccount) -> CloseReady {
        CloseReady {
            account: Pubkey::new_from_array([1; 32]),
            address: Pubkey::new_from_array([2; 32]),
            state,
            lamports: 0,
            tokens: Vec::new(),
            stakes: Vec::new(),
            stakes_unread: None,
            nonces: Vec::new(),
            nonces_unread: None,
        }
    }

    #[test]
    fn a_wallet_that_holds_something_moves_it_out_first_and_cannot_close() {
        let mut left = ready(CloseAccount::Open { rent: 900 });
        left.lamports = 1_500_000_000;
        left.nonces = vec![wallet_core::migrate::NonceHeld {
            address: Pubkey::new_from_array([3; 32]),
            lamports: 1_447_680,
        }];
        let offer = close_offer(&VectorClose::Ready(left));
        assert!(offer.shown);
        assert!(offer.move_out);
        assert!(!offer.close);
        assert_eq!(
            offer.held,
            vec!["1.5 SOL".to_string(), "1 nonce account".into()]
        );
        assert!(offer.refusal.unwrap().contains("Move everything out"));
        assert!(!offer.remove);
    }

    #[test]
    fn an_emptied_wallet_can_close_and_has_nothing_to_move() {
        let offer = close_offer(&VectorClose::Ready(ready(CloseAccount::Open { rent: 900 })));
        assert!(offer.shown && offer.close);
        assert!(!offer.move_out && !offer.remove);
        assert!(offer.held.is_empty());
        assert_eq!(offer.refusal, None);
    }

    #[test]
    fn a_wallet_whose_stakes_were_not_listed_cannot_close() {
        let mut unread = ready(CloseAccount::Open { rent: 900 });
        unread.stakes_unread = Some("the node refused".into());
        let offer = close_offer(&VectorClose::Ready(unread));
        assert!(!offer.close && !offer.move_out);
        assert!(offer.refusal.is_some());
    }

    #[test]
    fn an_account_made_just_now_waits_a_slot() {
        let offer = close_offer(&VectorClose::Ready(ready(CloseAccount::CreatedNow {
            slot: 10,
        })));
        assert!(offer.shown && !offer.close);
        assert!(offer.refusal.unwrap().contains("Try again in a moment"));
    }

    #[test]
    fn an_account_never_created_here_shows_no_section() {
        assert_eq!(close_offer(&VectorClose::Absent), CloseOffer::default());
        assert!(!close_offer(&VectorClose::Absent).shown);
    }

    #[test]
    fn after_a_close_landed_the_wallet_can_be_removed() {
        let offer = close_offer(&VectorClose::Closed(wallet_core::TxId::Signature(
            [2; 64].into(),
        )));
        assert!(offer.shown && offer.remove);
        assert!(!offer.close && !offer.move_out);
    }
}
