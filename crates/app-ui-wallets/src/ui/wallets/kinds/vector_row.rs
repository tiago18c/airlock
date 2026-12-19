//! What a Vector wallet's row says of its account, and the steps that move
//! its account along: initializing it, and for a hash-based key, the next
//! key it rotates into.

use super::*;
use crate::ui::transfer::send::PayloadShare;
use std::collections::HashMap;
use wallet_core::protocol::QrObject;
use wallet_core::vector::{
    account_state, leaf_status_note, moved, warn_leaves, AnotherAttempt, SchemeId, VectorAccount,
    WalletAccount, WalletKeys, XMSS_LEAVES, XMSS_RECOVERY_LEAVES,
};

/// What Rotate key says before a restored wallet spends another attempt.
pub(in crate::ui) fn another_attempt_text(attempt: &AnotherAttempt) -> String {
    let now = SchemeId::show_nonce(&attempt.now);
    let earlier = match attempt.earlier {
        Some(nonce) => format!(
            "A rotation of {} signed here at nonce {}… has not landed, and the node says the account is at nonce {now}… now.",
            attempt.label,
            SchemeId::show_nonce(&nonce)
        ),
        None => format!(
            "A rotation of {} signed here has not landed, and the node says the account is at nonce {now}… now.",
            attempt.label
        ),
    };
    let key = if attempt.other_key {
        format!(
            " It also says the account holds another key than the one this device signs with (SHA-256 {}…), with {} of its leaves used: another attempt takes that key first.",
            &SchemeId::Xmss.show_key(&attempt.key)[..8],
            attempt.floor
        )
    } else {
        String::new()
    };
    let left = match attempt.left {
        1 => "This is the last attempt left.".to_string(),
        left => format!("{left} attempts are left, this one included."),
    };
    format!(
        "{earlier}{key} If the account really moved, that rotation cannot land, and signing again spends another of the leaves kept for recovering the key. {left} A node that is wrong or behind can waste them all, so send the earlier rotation again first, or check the node, unless you know the account acted since."
    )
}

/// A button of the panel that asks before a restored wallet spends another
/// attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum AnotherButton {
    Cancel,
    SendEarlier,
    SignAnother,
}

/// What a press does: Rotate key (`confirmed` the attempt the person
/// confirmed, `None` for a press of Rotate key itself), send the rotation
/// kept here again, or close the panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) enum RowAction {
    Close,
    Resend,
    Rotate { confirmed: Option<AnotherAttempt> },
}

/// What each button of that panel does, `shown` the attempt it shows. Only
/// Sign another attempt confirms, and only at the state it was shown at.
pub(in crate::ui) fn another_action(button: AnotherButton, shown: &AnotherAttempt) -> RowAction {
    match button {
        AnotherButton::Cancel => RowAction::Close,
        AnotherButton::SendEarlier => RowAction::Resend,
        AnotherButton::SignAnother => RowAction::Rotate {
            confirmed: Some(shown.clone()),
        },
    }
}

/// What Rotate key itself does, online: a press confirms nothing.
pub(in crate::ui) const ROTATE_PRESS: RowAction = RowAction::Rotate { confirmed: None };

/// What the chain says of a Vector wallet's account.
#[derive(Clone, PartialEq, Eq)]
enum VectorChain {
    Loading,
    /// No account, or one that is not a complete Vector account yet:
    /// Initialize creates or finishes it. `steps`: for an account created by
    /// several transactions of which some landed, how many are left of how
    /// many.
    Uninitialized {
        steps: Option<usize>,
    },
    /// The program's `Migrate` moved the account, finished or not, to a key
    /// the wallet does not hold, of the scheme `now` (`None`: one this build
    /// does not know). The wallet can no longer act for it.
    Moved {
        now: Option<SchemeId>,
    },
    /// Something at the address that no `Initialize` makes into the
    /// wallet's account, and why: another owner's, or one whose key or data
    /// length the program would not have written.
    Unusable(String),
    /// An XMSS account part way through its rotation: the move to its next
    /// key landed, and the transaction that gives the account that key has
    /// not. Sending the rotation again finishes it.
    Rotating,
    Ready {
        nonce: String,
        leaves_left: Option<u32>,
    },
    Failed(String),
}

/// What is at each Vector wallet's account, by address, with the wallet's
/// scheme, or why the read failed.
type ReadAccounts = Result<HashMap<Pubkey, (SchemeId, WalletAccount)>, String>;

/// What the chain says of every Vector wallet's account, read for all of
/// them in one request when the Wallets pane opens, and again after one is
/// initialized.
#[derive(Clone, Copy)]
pub struct VectorReads {
    /// By address. `None` while reading.
    read: Signal<Option<ReadAccounts>>,
    /// Bumped to read again.
    turn: Signal<u32>,
}

impl VectorReads {
    fn chain(&self, address: &Pubkey) -> VectorChain {
        match &*self.read.read() {
            None => VectorChain::Loading,
            Some(Err(problem)) => VectorChain::Failed(problem.clone()),
            Some(Ok(accounts)) => match accounts.get(address) {
                None => VectorChain::Loading,
                Some((_, WalletAccount::Ready(account))) => VectorChain::Ready {
                    nonce: SchemeId::show_nonce(&account.nonce),
                    leaves_left: leaves_left(account),
                },
                Some((_, WalletAccount::Moved { now })) => VectorChain::Moved { now: *now },
                Some((_, WalletAccount::Unusable(why))) => VectorChain::Unusable(why.to_string()),
                Some((scheme, WalletAccount::Unfinished { len })) => VectorChain::Uninitialized {
                    steps: Some(wallet_flows::vector::transactions_left(*scheme, Some(*len))),
                },
                Some((_, WalletAccount::Absent)) => VectorChain::Uninitialized { steps: None },
                // A `Migrate` named the wallet's key: its `Initialize`s
                // finish the account as they would create it.
                Some((scheme, WalletAccount::Committed)) => VectorChain::Uninitialized {
                    steps: Some(wallet_flows::vector::transactions_left(*scheme, None)),
                },
                Some((_, WalletAccount::Rotating { .. })) => VectorChain::Rotating,
            },
        }
    }

    /// The chain has no Vector account at `address` yet, so the wallet
    /// cannot send: it has nothing to sign with on chain until it is
    /// initialized. False while reading, or when the read failed.
    pub(super) fn uninitialized(&self, address: &Pubkey) -> bool {
        matches!(self.chain(address), VectorChain::Uninitialized { .. })
    }

    /// The chain has the complete account at `address`, which the wallet's
    /// key signs for. False while reading, or when the read failed.
    pub(super) fn ready(&self, address: &Pubkey) -> bool {
        matches!(self.chain(address), VectorChain::Ready { .. })
    }

    /// For an account at `address` that is part way created: how many
    /// transactions are left, as planned now.
    pub(super) fn steps_left(&self, address: &Pubkey) -> Option<usize> {
        match self.chain(address) {
            VectorChain::Uninitialized { steps } => steps,
            _ => None,
        }
    }

    /// The program's `Migrate` moved the account at `address` to another
    /// scheme or key, which the wallet does not hold: it can no longer act
    /// for it. False while reading, or when the read failed.
    pub(super) fn moved(&self, address: &Pubkey) -> bool {
        matches!(self.chain(address), VectorChain::Moved { .. })
    }

    /// The account at `address` is part way through a rotation of its key.
    /// False while reading, or when the read failed.
    pub(super) fn rotating(&self, address: &Pubkey) -> bool {
        matches!(self.chain(address), VectorChain::Rotating)
    }

    /// What is at `address` is not an account the wallet can use, and no
    /// `Initialize` makes it one. False while reading, or when the read
    /// failed.
    pub(super) fn unusable(&self, address: &Pubkey) -> bool {
        matches!(self.chain(address), VectorChain::Unusable(_))
    }

    fn account(&self, address: &Pubkey) -> Option<VectorAccount> {
        match &*self.read.read() {
            Some(Ok(accounts)) => match accounts.get(address) {
                Some((_, WalletAccount::Ready(account))) => Some(account.clone()),
                _ => None,
            },
            _ => None,
        }
    }

    pub(in crate::ui) fn again(mut self) {
        self.turn += 1;
    }
}

/// Provide [`VectorReads`] for the Vector wallets among `wallets`.
///
/// An account the read finds moved by the program's `Migrate` to a key this
/// vault holds that no Vector wallet signs with yet is this app's own move,
/// or one another device that holds the same key sent: the wallet takes
/// that key ([`Session::install_migration`]), and with the new list the
/// accounts are read again. Only while the vault is open, since an
/// account's post-quantum key is made from its seed.
pub fn use_vector_reads(wallets: &[WalletSummary]) {
    let session = use_context::<Session>();
    let network = crate::state::use_network();
    let online = network.is_some();
    // Each account, with the scheme and key the wallet signs with and the
    // ones it was created with when moved since: what tells a moved account
    // from the wallet's own.
    let accounts: Vec<(WalletId, WalletKeys)> = wallets
        .iter()
        .filter_map(|wallet| Some((wallet.id, wallet.contract.as_ref()?.vector_keys()?)))
        .collect();
    let mut read = use_signal(|| None);
    let turn = use_signal(|| 0u32);
    // Bumped by each read, so an older answer is dropped.
    let mut generation = use_signal(|| 0u32);
    use_context_provider(|| VectorReads { read, turn });
    use_effect(use_reactive!(|(accounts, online)| {
        let _ = turn();
        let Some(network) = network.filter(|_| online && !accounts.is_empty()) else {
            return;
        };
        let mine = *generation.peek() + 1;
        generation.set(mine);
        read.set(None);
        spawn(async move {
            let keys: Vec<WalletKeys> = accounts.iter().map(|(_, keys)| keys.clone()).collect();
            let rpc = network.rpc();
            let found: ReadAccounts = match &rpc {
                Err(err) => Err(err.to_string()),
                Ok(rpc) => wallet_flows::vector::read_wallet_accounts(rpc.as_ref(), &keys)
                    .await
                    .map(|read| {
                        keys.iter()
                            .zip(read)
                            .map(|(keys, read)| (keys.account, (keys.scheme, read)))
                            .collect()
                    })
                    .map_err(|err| err.to_string()),
            };
            let moved: Vec<(WalletId, Pubkey)> = match &found {
                Ok(read) => accounts
                    .iter()
                    .filter(|(_, keys)| {
                        matches!(
                            read.get(&keys.account),
                            Some((_, WalletAccount::Moved { .. }))
                        )
                    })
                    .map(|(id, keys)| (*id, keys.account))
                    .collect(),
                Err(_) => Vec::new(),
            };
            if *generation.peek() == mine {
                read.set(Some(found));
            }
            let Ok(rpc) = rpc else {
                return;
            };
            if !session.is_unlocked() {
                return;
            }
            for (id, account) in moved {
                let targets = session.migration_targets(id);
                if targets.is_empty() {
                    continue;
                }
                let keys: Vec<(SchemeId, Vec<u8>)> = targets
                    .iter()
                    .map(|target| (target.scheme, target.key.clone()))
                    .collect();
                let Ok(Some(index)) =
                    wallet_flows::vector::moved_to_which(rpc.as_ref(), &account, &keys).await
                else {
                    continue;
                };
                // A refusal leaves the wallet as it was: its line says it
                // can no longer act, as for any other move.
                let _ = session.install_migration(id, targets[index].target).await;
            }
        });
    }));
}

/// The transactions still to come for an account part way created, as
/// planned now, in words true at any length: how many are left, and not of
/// how many, which the account's length does not say. At least: should two
/// of its steps no longer fit in one, there are more.
pub(in crate::ui) fn still_to_come(left: usize) -> String {
    if left == 1 {
        "at least one more transaction finishes it".to_string()
    } else {
        format!("at least {left} more transactions finish it")
    }
}

/// What an account part way created, `left` transactions to go, says: how
/// far it is, and that the same Initialize goes on.
pub(super) fn partly_created(left: usize) -> String {
    format!(
        "Part way created on this cluster: {}. It can receive now, and send once they have landed; it keeps what it holds. Initialize goes on from where the chain has it.",
        still_to_come(left)
    )
}

/// For a scheme whose account takes several transactions to create, what
/// Initialize sends.
fn creation_note(scheme: SchemeId) -> Option<String> {
    let of = scheme.initialize_transactions(None).len();
    (of > 1).then(|| {
        format!(
            "Its account is created by {of} transactions, one after another (more, should two of its steps no longer fit in one), each fee paid by the fee payer. If they stop part way, Initialize goes on from where the chain has it."
        )
    })
}

/// What its fee payer pays of the rent of a Vector wallet's account, and
/// that it comes back: all of it, or what the account does not hold yet,
/// once part of its creation landed or SOL was sent to it first.
pub(in crate::ui) fn rent_note(cost: wallet_flows::vector::CreationRent) -> String {
    let rent = crate::ui::format_sol(cost.rent);
    let owed = cost.owed();
    if cost.holds == 0 {
        format!(
            "Its account's rent, {rent}, is paid by the fee payer and stays in the account: it comes back when the wallet is closed."
        )
    } else if owed == 0 {
        format!(
            "Its account holds its rent, {rent}, already: it comes back when the wallet is closed."
        )
    } else {
        let owed = crate::ui::format_sol(owed);
        format!(
            "Of its account's rent, {rent}, the account holds part already and the fee payer pays the {owed} left. The rent stays in the account: it comes back when the wallet is closed."
        )
    }
}

/// The account of the Vector wallet `id`, at `address`, as the chain has it.
#[component]
pub(super) fn VectorFacts(
    id: WalletId,
    address: Pubkey,
    scheme: SchemeId,
    shown_key: String,
    held_by: String,
    /// The key is kept with the wallet on this device.
    held_here: bool,
    /// Leave out the scheme, the key and where it signs, where they are
    /// shown elsewhere: only the account's state and its steps.
    #[props(default)]
    state_only: bool,
) -> Element {
    let session = use_context::<Session>();
    let network = crate::state::use_network();
    let phone = app_ui_kit::ui::use_phone_layout();
    let mut error = use_signal(|| None::<String>);
    let mut note = use_signal(|| None::<String>);
    let mut busy = use_signal(|| false);
    // Online, Rotate key reads the account before it signs.
    let rotating = use_signal(|| false);
    // A restored wallet's earlier attempt is still out: what to confirm
    // before another is signed.
    let mut another = use_signal(|| None::<AnotherAttempt>);
    let reads = use_context::<VectorReads>();
    let chain = move || reads.chain(&address);
    // The last rotation signed here, shown as a QR until it is closed.
    let mut rotation = use_signal(|| None::<QrObject>);
    let is_xmss = scheme == SchemeId::Xmss;
    let rotates_here = is_xmss && held_here;
    let online = network.is_some();
    // Leaves this device has used, from its own record: what an airgapped
    // device knows without the chain.
    let used_here = (session.wallets)()
        .summaries
        .iter()
        .find(|wallet| wallet.id == id)
        .and_then(|wallet| wallet.contract.clone())
        .and_then(|kind| match kind.vector_settings()?.authority {
            Authority::Held { next_leaf, .. } => Some(*next_leaf),
            Authority::Wallet { .. } | Authority::Outside => None,
        })
        .filter(|_| rotates_here);
    let kind = (session.wallets)()
        .summaries
        .iter()
        .find(|wallet| wallet.id == id)
        .and_then(|wallet| wallet.contract.clone());
    let phrase = kind
        .as_ref()
        .and_then(WalletKind::vector_phrase)
        .map(|phrase| (phrase.index, phrase.restored));
    let created_with = kind
        .as_ref()
        .and_then(WalletKind::vector_settings)
        .map(|settings| settings.key.to_vec())
        .unwrap_or_default();
    // What the chain says of the account, as a QR for the device that holds
    // the key, which cannot read it.
    let mut show_state = use_signal(|| false);
    let state_read = reads
        .account(&address)
        .map(|read| account_state(&address, &read, &created_with));
    // What is shown: the state, and beside it, once the account moved, which
    // signature moved it, read from the node as the panel opens. `true`
    // when that was looked for and not found.
    let mut state_shown = use_signal(|| None::<Result<(Vec<QrObject>, bool), String>>);
    let open_state = {
        let state_read = state_read.clone();
        let created_with = created_with.clone();
        move |_| {
            let Some(state) = state_read.clone() else {
                return;
            };
            state_shown.set(None);
            show_state.set(true);
            let created_with = created_with.clone();
            spawn(async move {
                state_shown.set(Some(
                    crate::actions::wallets::account_state_objects(session, state, created_with)
                        .await,
                ));
            });
        }
    };
    // A rotation signed here that the chain does not show yet. Online, the
    // chain says whether it landed.
    let pending = session
        .pending_rotation(&address)
        .filter(|_| rotates_here)
        .filter(|next| {
            reads
                .account(&address)
                .and_then(|account| account.current_key().map(<[u8]>::to_vec))
                .as_ref()
                != Some(next)
        });

    // The same, with its signatures: shown or sent again without signing.
    let kept = session
        .kept_rotation(&address)
        .filter(|_| rotates_here && pending.is_some());
    let kept_nonces = kept.as_ref().map_or(0, |kept| kept.signed.len());
    // How many more times a wallet restored from its phrase can sign its
    // rotation, once the vault is unlocked.
    let restored = phrase.is_some_and(|(_, restored)| restored);
    let recovery_left = restored.then(|| session.recovery_left(id)).flatten();
    // A rotation the device that holds the key gave this one to send, and
    // where the chain says it stands.
    let received = session
        .received_rotation(&address)
        .filter(|_| online && !held_here)
        .and_then(|rotation| {
            let account = reads.account(&address)?;
            let current = account
                .current_key()
                .map_or_else(|| created_with.clone(), <[u8]>::to_vec);
            Some(if current == rotation.next_key {
                Received::Landed
            } else if rotation
                .signed
                .iter()
                .any(|signed| signed.nonce == account.nonce)
            {
                Received::Waiting
            } else {
                Received::Overtaken
            })
        });
    let landed = received == Some(Received::Landed);
    use_effect(use_reactive!(|(address, landed)| {
        if landed {
            session.forget_received_rotation(&address);
        }
    }));
    // A rotation part way, and what finishes it here: the one signed here,
    // kept, or the one given to this device to send.
    let finish_kept = rotates_here && session.kept_rotation(&address).is_some();
    let finish_received = online && !held_here && session.received_rotation(&address).is_some();
    // Part way through a rotation, its move already landed: Finish rotation
    // is the one step left, so the notes and the button of a rotation still
    // to send are not shown.
    let mid_rotation = matches!(chain(), VectorChain::Rotating);
    let send_again = move |_| {
        error.set(None);
        let Some(rotation) = session.received_rotation(&address) else {
            return;
        };
        spawn(async move {
            if let Err(err) = crate::actions::wallets::send_rotation(session, rotation).await {
                error.set(Some(err));
            }
        });
    };
    let show_kept = move |_| {
        if let Some(kept) = session.kept_rotation(&address) {
            rotation.set(Some(QrObject::KeyRotation(kept)));
        }
    };

    let taking = use_signal(|| false);
    use_effect(use_reactive!(|(id, address, created_with)| {
        // Read again once the vault is unlocked: the prepared key is in it.
        if !session.is_unlocked() {
            return;
        }
        if let Some(account) = reads.account(&address) {
            let state = account_state(&address, &account, &created_with);
            install_when_landed(session, id, state, taking, note, error, reads);
        }
    }));
    // What the fee payer pays of the account's rent, while it is to create
    // or part way, read again with the account.
    let mut rent = use_signal(|| None::<wallet_flows::vector::CreationRent>);
    use_effect(move || {
        let waiting = matches!(chain(), VectorChain::Uninitialized { .. });
        let Some(network) = network.filter(|_| waiting) else {
            return;
        };
        spawn(async move {
            let Ok(rpc) = network.rpc() else {
                return;
            };
            if let Ok(cost) =
                wallet_flows::vector::creation_rent(rpc.as_ref(), scheme, &address).await
            {
                rent.set(Some(cost));
            }
        });
    });
    let initialize = move |_| {
        error.set(None);
        busy.set(true);
        spawn(async move {
            match crate::actions::wallets::initialize_vector(session, id).await {
                Ok(()) => reads.again(),
                Err(err) => error.set(Some(err)),
            }
            busy.set(false);
        });
    };
    // Every press of the panel, and Rotate key itself, goes through here.
    let mut act = move |action: RowAction| {
        error.set(None);
        match action {
            RowAction::Close => another.set(None),
            RowAction::Resend => {
                another.set(None);
                spawn(async move {
                    if let Err(err) =
                        crate::actions::wallets::resend_kept_rotation(session, id).await
                    {
                        error.set(Some(err));
                    }
                });
            }
            RowAction::Rotate { confirmed } => {
                note.set(None);
                rotate_online(
                    session, id, confirmed, rotating, another, note, error, reads,
                );
            }
        }
    };
    let mut press_another = move |button: AnotherButton| {
        if let Some(shown) = another.peek().clone() {
            act(another_action(button, &shown));
        }
    };
    let rotate = move |_| {
        error.set(None);
        note.set(None);
        another.set(None);
        session.when_unlocked("Unlock the vault to rotate the key.", move || {
            if online {
                // This device reads the account itself, takes the read as a
                // scanned state where it knows no better, signs and sends.
                act(ROTATE_PRESS);
                return;
            }
            match session.sign_rotation(id) {
                Ok(made) => rotation.set(Some(QrObject::KeyRotation(made))),
                Err(err) => error.set(Some(err)),
            }
        });
    };

    rsx! {
        if !state_only {
            p { class: "wallet-fact",
                span { class: "muted", "Scheme" }
                span { "{scheme.label()}" }
            }
            p { class: "wallet-fact",
                span { class: "muted", title: "{scheme.shown_key_is()}", "{key_fact_name(scheme)}" }
                span { class: "mono key-hash-text", title: "{scheme.shown_key_is()}", "{shown_key}" }
            }
            p { class: "wallet-fact",
                span { class: "muted", "Signs with" }
                span { "{held_by}" }
            }
        }
        if !online && held_here {
            p { class: "note on-card",
                "Initializing the account needs a fee payer and a recent blockhash, so it is done from an online device. Use Export public key, add the key there under Add wallet, From another device, and initialize it in that wallet's Settings. This device then signs what that one prepares."
            }
        } else if !online {
            p { class: "muted", "Account state is available when the app is online." }
        }
        if !online {
            if let Some(used) = used_here {
                p { class: "wallet-fact",
                    span { class: "muted", "Leaves used here" }
                    span { "{used} of {XMSS_LEAVES}" }
                }
                if let Some(warning) = leaf_status_note(SchemeId::Xmss, used) {
                    p { class: "warn", "{warning}" }
                }
            }
        }
        if online { match chain() {
            VectorChain::Loading => rsx! {
                p { class: "muted", "Reading the account…" }
            },
            VectorChain::Failed(problem) => rsx! {
                p { class: "warn", "{problem}" }
            },
            // On a wallet's row the notice is an icon beside its chips,
            // which sends to Settings (`NotSetUp` in `contract_row`): the
            // step is here, in Settings, alone.
            VectorChain::Uninitialized { .. } if !state_only => rsx! {},
            // A creation that stopped part way: the same Initialize goes on
            // from the chain.
            VectorChain::Uninitialized { steps: Some(left) } => rsx! {
                div { class: "note on-card vector-init",
                    p { "{partly_created(left)}" }
                    if let Some(cost) = rent() {
                        p { class: "vector-rent", "{rent_note(cost)}" }
                    }
                    button {
                        disabled: busy(),
                        onclick: initialize,
                        if busy() { "Preparing…" } else { "Initialize" }
                    }
                }
            },
            // On a phone the notice holds the button, the facts said in
            // fewer words.
            VectorChain::Uninitialized { .. } if phone => rsx! {
                div { class: "note on-card vector-init",
                    p { "Not initialized on this cluster. It can receive now, and send once initialized; it keeps what it holds." }
                    if let Some(note) = creation_note(scheme) {
                        p { "{note}" }
                    }
                    if let Some(cost) = rent() {
                        p { class: "vector-rent", "{rent_note(cost)}" }
                    }
                    button {
                        disabled: busy(),
                        onclick: initialize,
                        if busy() { "Preparing…" } else { "Initialize" }
                    }
                }
            },
            VectorChain::Uninitialized { .. } => rsx! {
                p { class: "note on-card",
                    "Not initialized on this cluster yet. It can already receive SOL and tokens; initializing keeps what it holds. It cannot send until then."
                }
                if let Some(note) = creation_note(scheme) {
                    p { class: "note on-card", "{note}" }
                }
                if let Some(cost) = rent() {
                    p { class: "note on-card vector-rent", "{rent_note(cost)}" }
                }
                div { class: "btn-row on-card",
                    button { disabled: busy(), onclick: initialize,
                        if busy() { "Preparing…" } else { "Initialize" }
                    }
                }
            },
            // On a wallet's row its note says so (`NotSetUp::VectorMoved`),
            // and there is no step to take: said once, here in Settings.
            VectorChain::Moved { .. } | VectorChain::Unusable(_) | VectorChain::Rotating
                if !state_only => rsx! {},
            VectorChain::Rotating => rsx! {
                div { class: "note on-card vector-init",
                    p {
                        "Part way through a key rotation: the move to its next key landed, and the transaction that gives the account that key has not. Nothing can sign for it until then. Anyone can send that transaction, and the fee payer pays only its fee."
                    }
                    if finish_kept {
                        button { class: "sm", onclick: move |_| act(RowAction::Resend), "Finish rotation" }
                    } else if finish_received {
                        button { class: "sm", onclick: send_again, "Finish rotation" }
                    } else {
                        p { class: "muted",
                            "Press Finish rotation on the device that signed the rotation, or on the one it was given to."
                        }
                    }
                }
            },
            VectorChain::Unusable(why) => rsx! {
                p { class: "warn",
                    "The account at this wallet's address is not one it can use, and Initialize cannot make it one: {why}"
                }
            },
            // The address is the program's PDA of the seed this wallet's
            // key makes, so an account there that holds another verifier or
            // key is this one, moved to a key the wallet does not hold.
            VectorChain::Moved { now } => {
                let moved = moved(scheme, now);
                rsx! {
                    p { class: "warn", "{moved}" }
                }
            },
            VectorChain::Ready { nonce, leaves_left } => {
                let used = leaves_left.map(|left| XMSS_LEAVES.saturating_sub(left));
                let leaf_note = used.and_then(|used| leaf_status_note(SchemeId::Xmss, used));
                let due = used.is_some_and(warn_leaves);
                rsx! {
                    p { class: "wallet-fact",
                        span { class: "muted", "Nonce" }
                        span { class: "mono", "{nonce}…" }
                    }
                    if let Some(left) = leaves_left {
                        p { class: "wallet-fact",
                            span { class: "muted", "Leaves left" }
                            span { "{left}" }
                        }
                    }
                    if let Some(note) = leaf_note {
                        p { class: "warn", "{note}" }
                    }
                    if due && !held_here {
                        p { class: "note",
                            "On the device that holds this key, press Rotate key in this wallet's Settings, then scan or paste what it shows on Review and Sign here. This device sends it, paid by the fee payer."
                        }
                    }
                }
            },
        }}
        if let Some((index, restored)) = phrase {
            p { class: "wallet-fact",
                span { class: "muted", "Recovery phrase" }
                if scheme.is_stateful() {
                    span { "signs with key number {index}" }
                } else {
                    span { "makes this wallet's key" }
                }
            }
            if restored && !mid_rotation {
                p { class: "warn",
                    "Restored from its recovery phrase. It signs nothing until it has moved to its next key: "
                    if !online {
                        "scan the account's state from the online device on Review and Sign, then press Rotate key and send what it shows at once."
                    } else if matches!(chain(), VectorChain::Uninitialized { .. }) {
                        if state_only {
                            "its account is not on this cluster yet, so press Initialize above first, then Rotate key below."
                        } else {
                            "its account is not on this cluster yet, so press Initialize in this wallet's Settings first, then Rotate key there."
                        }
                    } else if state_only {
                        "press Rotate key below. This device reads the account's state from the node, signs the move, and opens it on Review and Sign to send at once."
                    } else {
                        // A wallet's line shows its warnings and nothing
                        // else (`.wallet-status`): no button is on it.
                        "press Rotate key in this wallet's Settings. This device reads the account's state from the node, signs the move, and opens it on Review and Sign to send at once."
                    }
                }
                p { class: "warn",
                    match recovery_left {
                        Some(0) => "No attempt at moving it is left on this device: every leaf kept for recovery has signed. A rotation already signed can still be sent again.".to_string(),
                        Some(1) => "1 attempt at moving it is left on this device.".to_string(),
                        Some(left) => format!("{left} attempts at moving it are left on this device."),
                        None => format!("It has at most {XMSS_RECOVERY_LEAVES} attempts at moving it. Unlock the vault to see how many are left."),
                    }
                    " An attempt is spent only when the account's nonce moved before a rotation landed, because something signed before the key was lost landed first. Send anything like that, or let it go, before you rotate. Every attempt after the first is asked about first: a node that is wrong can waste them."
                }
                p { class: "warn",
                    "Do not type this phrase into another device until a rotation has landed. A second copy would sign with the same leaves, and two signatures with one leaf give the key away."
                }
            }
        }
        if let Some(received) = received {
            match received {
                Received::Waiting => rsx! {
                    p { class: "warn", role: "status",
                        "The rotation scanned for this wallet has not landed: the account still holds its old key. If its transaction was sent and is gone, send it again."
                    }
                    div { class: "btn-row",
                        button { class: "sm",
                            title: "Build the rotation's transaction again, on a new blockhash, and open it in Review and Sign. The key device does not have to sign again.",
                            onclick: send_again,
                            "Send rotation again"
                        }
                    }
                },
                Received::Overtaken => rsx! {
                    p { class: "warn", role: "alert",
                        "The rotation scanned for this wallet can no longer land: the account's nonce moved first. Show the account state to the device that holds the key, press Rotate key there again, and scan what it shows."
                    }
                },
                Received::Landed => rsx! {
                    p { class: "note", role: "status",
                        "The rotation landed: the account holds its next key. Show the account state to the device that holds the key, so it signs with it."
                    }
                },
            }
        }
        if scheme.is_stateful() && !held_here && online && state_read.is_some() {
            div { class: "btn-row",
                button { class: "sm",
                    title: if is_xmss {
                        "Show what the chain says of this account, for the device that holds its key: where its nonce is, its leaves, and the key it holds. A device restored from a recovery phrase needs it before it can rotate."
                    } else {
                        "Show what the chain says of this account, for the device that holds its key: where its nonce is, and the key it holds. Once it shows a transaction landed, that device moves to its next key and makes the one after it."
                    },
                    onclick: open_state,
                    "Show account state"
                }
            }
        }
        if show_state() {
            div { class: "modal-backdrop", onclick: move |_| show_state.set(false),
                div { class: "modal", onclick: move |evt| evt.stop_propagation(),
                    div { class: "stack",
                        h3 { "Account state" }
                        match state_shown() {
                            None => rsx! {
                                p { class: "note", role: "status",
                                    "Reading which transaction moved the account to its key…"
                                }
                            },
                            Some(Err(err)) => rsx! {
                                p { class: "error", "{err}" }
                            },
                            Some(Ok((objects, missing))) => rsx! {
                                p { class: "lede",
                                    "On the device that holds the key, scan this on Review and Sign or paste the text there. It is read from the chain now, and goes out of date when the account acts."
                                }
                                if missing {
                                    p { class: "warn",
                                        "The node did not show which transaction moved the account to its key, among the transactions sent from this device and the account's last {wallet_flows::vector::MOVE_SEARCH} that succeeded, so this state says nothing of it. The device that holds the key then takes that key as a restored copy, and has to rotate once more: press Rotate key there."
                                    }
                                }
                                PayloadShare { objects,
                                    button { class: "ghost",
                                        onclick: move |_| show_state.set(false),
                                        "Close"
                                    }
                                }
                            },
                        }
                    }
                }
            }
        }
        if rotates_here {
            p { class: "note",
                "Keep this key on this device only, and never sign with a copy restored from a backup."
            }
            if mid_rotation {
            } else if pending.is_some() && online {
                p { class: "warn", role: "status",
                    "A rotation to the next key was signed here and has not landed. Press Rotate key to send it again: nothing new is signed unless the account's nonce moved."
                }
            } else if pending.is_some() {
                p { class: "warn", role: "status",
                    if kept_nonces == 1 {
                        "A rotation to the next key is signed, and this device has not been shown that it landed."
                    } else {
                        "A rotation to the next key is signed, once at each of {kept_nonces} nonces, and this device has not been shown that it landed."
                    }
                    " Show it again for the online device as often as needed: that signs nothing. Once it has landed, scan the account's state from the online device on Review and Sign, and this device signs with the next key."
                }
                if kept.is_some() {
                    div { class: "btn-row",
                        button { class: "sm",
                            title: "Show the rotation already signed, for the online device to send. Nothing is signed.",
                            onclick: show_kept,
                            "Show rotation again"
                        }
                    }
                }
            }
            if !mid_rotation {
            div { class: "btn-row",
                button { class: "sm",
                    disabled: rotating(),
                    title: if online {
                        "Read the account from the node, sign its move to a new XMSS key, and open it on Review and Sign, paid by the fee payer."
                    } else {
                        "Sign the move of the account to a new XMSS key, for the online device to send. Each press spends a leaf or two of the current key."
                    },
                    onclick: rotate,
                    if rotating() { "Reading the account and finding its key…" } else { "Rotate key" }
                }
            }
            }
            if let Some(attempt) = another() {
                div { class: "warn vector-another", role: "alert",
                    p { "{another_attempt_text(&attempt)}" }
                    div { class: "btn-row",
                        button { class: "ghost sm",
                            onclick: move |_| press_another(AnotherButton::Cancel),
                            "Cancel"
                        }
                        if attempt.earlier.is_some() {
                            button { class: "sm",
                                title: "Read the account again, twice, and open the rotation signed before on Review and Sign if it is still at the nonce that rotation was signed at. Nothing is signed.",
                                onclick: move |_| press_another(AnotherButton::SendEarlier),
                                "Send the earlier rotation again"
                            }
                        }
                        button { class: "sm danger",
                            disabled: rotating(),
                            title: "Read the account again, twice, and sign at the state shown here, with another leaf kept for recovery. If the node says something else by then, nothing is signed and the new state is shown.",
                            onclick: move |_| press_another(AnotherButton::SignAnother),
                            "Sign another attempt"
                        }
                    }
                }
            }
        }
        if let Some(text) = note() {
            p { class: "note", role: "status", "{text}" }
        }
        if let Some(err) = error() {
            p { class: "error", "{err}" }
        }
        if let Some(object) = rotation() {
            div { class: "modal-backdrop", onclick: move |_| rotation.set(None),
                div { class: "modal", onclick: move |evt| evt.stop_propagation(),
                    div { class: "stack",
                        h3 { "Key rotation" }
                        p { class: "lede",
                            "On the online device, scan this on Review and Sign or paste the text there. It sends the move to the new key, paid by this wallet's fee payer. It carries the new public key and signatures, never a secret."
                        }
                        PayloadShare { objects: vec![object],
                            button { class: "ghost",
                                onclick: move |_| rotation.set(None),
                                "Close"
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Rotate key on a device with a node (`rotate_online`): `confirmed` the
/// attempt of a restored wallet the person confirmed.
#[allow(clippy::too_many_arguments)]
fn rotate_online(
    session: Session,
    id: WalletId,
    confirmed: Option<AnotherAttempt>,
    mut rotating: Signal<bool>,
    mut another: Signal<Option<AnotherAttempt>>,
    mut note: Signal<Option<String>>,
    mut error: Signal<Option<String>>,
    reads: VectorReads,
) {
    use crate::actions::wallets::RotateOnline;
    rotating.set(true);
    another.set(None);
    let asked = confirmed.is_some();
    spawn(async move {
        match crate::actions::wallets::rotate_online(session, id, confirmed).await {
            Ok(RotateOnline::Landed(said) | RotateOnline::TakenRestored(said)) => {
                note.set(Some(said));
                reads.again();
            }
            Ok(RotateOnline::Sent) => {}
            Ok(RotateOnline::Another(attempt)) => {
                if asked {
                    note.set(Some(CHANGED_SINCE_ASKED.into()));
                }
                another.set(Some(attempt));
            }
            Err(err) => error.set(Some(err)),
        }
        rotating.set(false);
    });
}

/// Said when the account read after Sign another attempt is not the one
/// the person confirmed.
pub(in crate::ui) const CHANGED_SINCE_ASKED: &str = "The node says something other than what you confirmed, so nothing was signed. Here is what it says now.";

/// Where a rotation this device was given to send stands on chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Received {
    /// The account still holds its old key, at a nonce the rotation was
    /// signed at: it can still land.
    Waiting,
    /// The account's nonce moved first: nothing it carries can land.
    Overtaken,
    /// The account holds the key it names.
    Landed,
}

/// When the account already holds the next key this device made for it,
/// a transaction that moved it there has landed: the next key's seed
/// replaces the current one, as this device's alone when the node shows the
/// signature that moved it was made here, and as a restored copy's
/// otherwise (`take_landed_move`). Never before, since until then the
/// current seed is the only key that controls the account. `taking` keeps
/// a second read from starting the same while the first looks.
fn install_when_landed(
    session: Session,
    id: WalletId,
    state: wallet_core::protocol::AccountState,
    mut taking: Signal<bool>,
    mut note: Signal<Option<String>>,
    mut error: Signal<Option<String>>,
    reads: VectorReads,
) {
    let prepared = session.vector_prepared_next_key(id);
    if prepared.as_deref() != Some(state.key.as_slice()) || *taking.peek() {
        return;
    }
    taking.set(true);
    spawn(async move {
        match crate::actions::wallets::take_landed_move(session, id, state).await {
            Ok(said) => {
                note.set(Some(said));
                reads.again();
            }
            Err(err) => error.set(Some(err)),
        }
        taking.set(false);
    });
}

fn leaves_left(account: &VectorAccount) -> Option<u32> {
    account
        .next_leaf()
        .map(|next| XMSS_LEAVES.saturating_sub(next))
}

/// The name of the line that shows a key by [`SchemeId::show_key`]: "Key"
/// for an Ed25519 key, which is shown as itself, and what is shown for any
/// other.
pub(in crate::ui) fn key_fact_name(scheme: SchemeId) -> &'static str {
    match scheme {
        SchemeId::Ed25519 => "Key",
        SchemeId::MlDsa44 | SchemeId::Falcon512 | SchemeId::Xmss | SchemeId::Mayo2 => {
            "Key's SHA-256"
        }
    }
}

#[cfg(test)]
#[path = "vector_row_tests.rs"]
mod tests;
