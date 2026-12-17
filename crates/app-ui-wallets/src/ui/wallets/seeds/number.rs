//! One number of an account: its keys and wallets as compact rows, the +
//! that adds the keys and wallets not added yet with what the chain has
//! where each wallet would be, and what an Add under way or refused says.

use super::key_row::KeyRowItem;
use super::*;
use wallet_core::default_label;

/// The rows of one number, as items of its card's list: one per key, in the
/// order of [`NumberView::rows`], then the lines of [`NumberView::loose`].
/// Folded, only what [`NumberView::folded`] keeps.
#[component]
pub(in crate::ui) fn NumberItems(
    seed: SeedId,
    account_label: String,
    number: NumberView,
    collapsed: bool,
    /// This device holds the account's seed, so keys and wallets can be
    /// added and removed here.
    held: bool,
) -> Element {
    let index = number.index;
    if collapsed {
        return match number.folded() {
            Folded::Row(row) => rsx! {
                KeyRowItem {
                    key: "{row.scheme.label()}",
                    seed,
                    account_label,
                    index,
                    closed: number.closed(SeedKind::Vector { scheme: row.scheme }),
                    row: *row,
                    held,
                    folded: true,
                }
            },
            Folded::Wallet(wallet) => rsx! {
                CompactEntry { key: "{wallet.id}", wallet: *wallet }
            },
            Folded::Nothing => rsx! {},
        };
    }
    rsx! {
        for row in number.rows() {
            KeyRowItem {
                key: "{row.scheme.label()}",
                seed,
                account_label: account_label.clone(),
                index,
                closed: number.closed(SeedKind::Vector { scheme: row.scheme }),
                row,
                held,
                folded: false,
            }
        }
        for wallet in number.loose() {
            CompactEntry { key: "{wallet.id}", wallet }
        }
    }
}

/// A sub-account's name where it is shown by itself (D31): its own name
/// when it has one, else "Sub-account 2". Its number is the order it was
/// made in, which says nothing once it is named, so a name stands alone.
pub(in crate::ui) fn sub_title(index: u32, label: Option<&str>) -> String {
    match label {
        Some(label) => label.to_string(),
        None => format!("Sub-account {index}"),
    }
}

/// A sub-account's name inside a sentence: its own name, else
/// "sub-account 2".
pub(in crate::ui) fn sub_phrase(index: u32, label: Option<&str>) -> String {
    match label {
        Some(label) => label.to_string(),
        None => format!("sub-account {index}"),
    }
}

/// The name of number `index` of the account `account_label` in a
/// sentence: the account's own name for 0, else the sub-account's
/// ([`sub_phrase`]) and its account's, "Payroll of Treasury".
pub(in crate::ui) fn number_name(
    account_label: &str,
    index: u32,
    sub_label: Option<&str>,
) -> String {
    match index {
        0 => account_label.to_string(),
        n => format!("{} of {account_label}", sub_phrase(n, sub_label)),
    }
}

/// The name given to number `index` of the account `seed`, when it has one.
pub(in crate::ui) fn sub_label_of(
    seeds: &[SeedRecord],
    seed: SeedId,
    index: u32,
) -> Option<String> {
    seeds
        .iter()
        .find(|record| record.id == seed)?
        .sub(index)?
        .label
        .clone()
}

/// Add the wallet of `kind` at number `index`, under [`default_label`], and
/// read the number's status again once it is added. What is under way and
/// a refusal show under the number's header ([`NumberWork`]). A signer or a
/// Vector wallet added online is then asked about ([`InitAsk`], D30), which
/// waits for that read.
///
/// An XMSS wallet is checked first (`check_xmss`): when another copy of
/// the words may hold the wallet and the chain shows no use, the person is
/// asked ([`XmssAsk`]) and nothing is added until they answer.
///
/// A key's own wallet ([`SeedKind::TypedSigner`]) is added as its key is
/// ([`add_key`]), which tells the person about it first ([`TypedAsk`]).
pub(in crate::ui) fn add_wallet(
    session: Session,
    work: SeedWork,
    network: Option<crate::state::online::Network>,
    seed: SeedId,
    account_label: String,
    index: u32,
    kind: SeedKind,
) {
    if let SeedKind::TypedSigner { scheme } = kind {
        add_key(session, work, network, seed, account_label, index, scheme);
        return;
    }
    add_wallet_now(session, work, network, seed, account_label, index, kind);
}

/// [`add_wallet`], with nothing left to say first.
pub(in crate::ui) fn add_wallet_now(
    session: Session,
    work: SeedWork,
    network: Option<crate::state::online::Network>,
    seed: SeedId,
    account_label: String,
    index: u32,
    kind: SeedKind,
) {
    use wallet_core::vector::XmssArrival;
    let sub_name = sub_label_of(&session.wallets.peek().seeds, seed, index);
    let label = default_label(&account_label, index, sub_name.as_deref(), kind);
    let at = (seed, index);
    work.set_error(at, None);
    work.set_adding(at, Some(Adding::Kind(kind)));
    crate::actions::spawn_app_task(async move {
        let added = if kind == XMSS {
            match crate::actions::wallets::check_xmss(session, seed, index).await {
                Err(err) => Err(err),
                Ok(check) => {
                    if matches!(check.arrival, XmssArrival::Ask(_)) {
                        work.set_adding(at, None);
                        work.ask_xmss(Some(XmssAsk {
                            seed,
                            account_label,
                            index,
                            check,
                        }));
                        return;
                    }
                    crate::actions::wallets::open_xmss(session, seed, index, &label, check, None)
                        .await
                        .map(|opened| (opened.added, opened.note))
                }
            }
        } else {
            session
                .open_kind(seed, index, kind, &label)
                .await
                .map(|added| (added, None))
                .map_err(crate::actions::sentence)
        };
        work.set_adding(at, None);
        after_add(
            session,
            work,
            network,
            seed,
            account_label,
            index,
            kind,
            added,
        );
    });
}

/// Add the XMSS wallet [`XmssAsk`] asked about, fresh or `restored` as the
/// person answered, then go on as [`add_wallet`] does.
pub(in crate::ui) fn add_xmss_answered(
    session: Session,
    work: SeedWork,
    network: Option<crate::state::online::Network>,
    ask: XmssAsk,
    restored: bool,
) {
    let XmssAsk {
        seed,
        account_label,
        index,
        check,
    } = ask;
    let sub_name = sub_label_of(&session.wallets.peek().seeds, seed, index);
    let label = default_label(&account_label, index, sub_name.as_deref(), XMSS);
    let at = (seed, index);
    work.set_error(at, None);
    work.set_adding(at, Some(Adding::Kind(XMSS)));
    crate::actions::spawn_app_task(async move {
        let added =
            crate::actions::wallets::open_xmss(session, seed, index, &label, check, Some(restored))
                .await
                .map(|opened| (opened.added, opened.note));
        work.set_adding(at, None);
        after_add(
            session,
            work,
            network,
            seed,
            account_label,
            index,
            XMSS,
            added,
        );
    });
}

const XMSS: SeedKind = SeedKind::Vector {
    scheme: SchemeId::Xmss,
};

/// Once a wallet of `kind` is added (`added`, with a note to show), read
/// the number again and ask to set it up; or show why it was refused.
#[allow(clippy::too_many_arguments)]
fn after_add(
    session: Session,
    work: SeedWork,
    network: Option<crate::state::online::Network>,
    seed: SeedId,
    account_label: String,
    index: u32,
    kind: SeedKind,
    added: Result<(Vec<WalletId>, Option<String>), String>,
) {
    let at = (seed, index);
    let key: NumberKey = (session.network_key(), seed, index);
    match added {
        Ok((added, note)) => {
            if note.is_some() {
                work.set_error(at, note);
            }
            if let Some(network) = network {
                work.read(network, key.clone());
                let asks = match kind {
                    // A key's own wallet has nothing to set up on chain.
                    SeedKind::Key | SeedKind::TypedSigner { .. } => false,
                    SeedKind::Signer | SeedKind::Vector { .. } => true,
                };
                // The Key comes first when it is added with it.
                if let Some(&wallet) = added.last().filter(|_| asks) {
                    work.ask_init(Some(InitAsk {
                        seed,
                        account_label,
                        index,
                        kind,
                        wallet,
                        network: key.0,
                    }));
                }
            }
        }
        Err(err) => work.set_error(at, Some(err)),
    }
}

/// Add the key of `scheme` at number `index`. Once it is added, and where
/// its Vector wallet can be added here, ask whether to add it too.
///
/// An ML-DSA-44 key is added with its wallet, at the address it signs for
/// itself, in a transaction format that is still a proposal: the person is
/// told first ([`TypedAsk`]), and nothing is added until they say so
/// ([`add_key_now`]).
pub(in crate::ui) fn add_key(
    session: Session,
    work: SeedWork,
    network: Option<crate::state::online::Network>,
    seed: SeedId,
    account_label: String,
    index: u32,
    scheme: SchemeId,
) {
    if wallet_core::TYPED_SIGNER_SCHEMES.contains(&scheme) {
        work.set_error((seed, index), None);
        work.ask_typed(Some(TypedAsk {
            seed,
            account_label,
            index,
            scheme,
        }));
        return;
    }
    add_key_now(session, work, network, seed, account_label, index, scheme);
}

/// [`add_key`], with nothing left to say first.
pub(in crate::ui) fn add_key_now(
    session: Session,
    work: SeedWork,
    network: Option<crate::state::online::Network>,
    seed: SeedId,
    account_label: String,
    index: u32,
    scheme: SchemeId,
) {
    let at = (seed, index);
    let key: NumberKey = (session.network_key(), seed, index);
    work.set_error(at, None);
    work.set_adding(at, Some(Adding::Key(scheme)));
    crate::actions::spawn_app_task(async move {
        let added = session.add_key(seed, index, scheme).await;
        work.set_adding(at, None);
        match added {
            Ok(_) => {
                let kind = SeedKind::Vector { scheme };
                // Its Vector wallet may be here already, where the key was
                // and only its own wallet was added now.
                let here = session.wallets.peek().summaries.iter().any(|wallet| {
                    wallet.seed_kind == Some(kind)
                        && wallet
                            .source
                            .as_ref()
                            .is_some_and(|source| source.is_at(seed, index))
                });
                if kinds_offered().contains(&kind) && !here {
                    if let Some(network) = network {
                        work.read(network, key);
                    }
                    work.ask(Some(KeyAsk {
                        seed,
                        account_label,
                        index,
                        scheme,
                    }));
                }
            }
            Err(err) => work.set_error(at, Some(crate::actions::sentence(err))),
        }
    });
}

/// The + on an account's or a sub-account's header: a menu of the keys its
/// number does not have yet, then the wallets of its keys not added, each
/// wallet with what the chain has where it would be. Picking one adds it.
/// None where nothing is left to add, or nothing can be added here.
#[component]
pub(in crate::ui) fn AddMenu(
    seed: SeedId,
    account_label: String,
    number: NumberView,
    /// This device holds the account's seed, so kinds can be added here.
    held: bool,
) -> Element {
    let session = use_context::<Session>();
    let work = use_context::<SeedWork>();
    let network = crate::state::use_network();
    let phone = crate::ui::use_phone_layout();
    let locked = !session.is_unlocked();
    let to_add = number.to_add();
    let index = number.index;
    let open_number = number.sub.is_some();
    let key: NumberKey = (session.network_key(), seed, index);
    let shown = offers_add(&to_add, held, locked);
    let mut open = use_signal(|| false);

    // Read once, when the + is first shown on this network. The answer is
    // kept by the screen, so a card shown again does not read again.
    let first = key.clone();
    use_effect(use_reactive!(|(first, open_number, shown)| {
        if let Some(network) = network.filter(|_| open_number && shown) {
            if !work.statuses.peek().contains_key(&first) {
                work.read(network, first.clone());
            }
        }
    }));

    if !shown {
        return rsx! {};
    }
    let read = (work.statuses)().get(&key).cloned();
    let reading = (work.reading)().contains(&key);
    let busy = (work.adding)().contains_key(&(seed, index));
    let name = if index == 0 {
        account_label.clone()
    } else {
        sub_phrase(
            index,
            number.sub.as_ref().and_then(|sub| sub.label.as_deref()),
        )
    };
    let label = format!("Add a key or a wallet to {name}");

    let pick = Callback::new(move |what: Addable| match what {
        Addable::Key(scheme) => add_key(
            session,
            work,
            network,
            seed,
            account_label.clone(),
            index,
            scheme,
        ),
        Addable::Wallet(kind) => add_wallet(
            session,
            work,
            network,
            seed,
            account_label.clone(),
            index,
            kind,
        ),
    });

    let items = move |(class, role): (&'static str, Option<&'static str>)| {
        let keys: Vec<(Addable, bool)> = to_add
            .iter()
            .copied()
            .filter(|(what, _)| is_key_offer(*what))
            .collect();
        let wallets: Vec<(Addable, bool)> = to_add
            .iter()
            .copied()
            .filter(|(what, _)| !is_key_offer(*what))
            .collect();
        rsx! {
            if !keys.is_empty() {
                p { class: "add-kind-group", aria_hidden: "true", "Keys" }
            }
            for (what, _) in keys {
                button { class: "{class} add-kind",
                    key: "key-{what.label()}",
                    role,
                    disabled: busy,
                    title: key_offer_title(what),
                    onclick: move |_| pick.call(what),
                    Icon { glyph: Glyph::Plus }
                    span { class: "add-kind-name", "{what.label()}" }
                    if matches!(what, Addable::Wallet(SeedKind::Key)) {
                        {status_chip(read.as_ref(), reading, SeedKind::Key)}
                    }
                }
            }
            if !wallets.is_empty() {
                p { class: "add-kind-group", aria_hidden: "true", "Wallets" }
            }
            for (what, closed) in wallets {
                button { class: "{class} add-kind",
                    key: "wallet-{what.label()}",
                    role,
                    disabled: closed || busy,
                    title: if closed {
                        "Closed on chain from this device. Its key is not used again: add one at another sub-account."
                    } else {
                        "Add this wallet of a key of the account"
                    },
                    onclick: move |_| pick.call(what),
                    Icon { glyph: Glyph::Plus }
                    span { class: "add-kind-name", "{what.label()}" }
                    if closed {
                        span { class: "chip", "closed" }
                    } else if let Addable::Wallet(kind) = what {
                        {status_chip(read.as_ref(), reading, kind)}
                    }
                }
            }
        }
    };

    if phone {
        return rsx! {
            button { class: "icon-btn sm seed-add",
                r#type: "button",
                title: "{label}",
                aria_label: "{label}",
                aria_haspopup: "dialog",
                aria_busy: busy,
                disabled: busy,
                onclick: move |_| open.set(true),
                Icon { glyph: Glyph::Plus }
            }
            ActionSheet { open, title: label.clone(), label: label.clone(),
                {items(("more-item", None))}
            }
        };
    }
    rsx! {
        div { class: "pane-menu seed-add-menu",
            onkeydown: move |evt: KeyboardEvent| {
                if evt.key() == Key::Escape {
                    open.set(false);
                }
            },
            button { class: "icon-btn sm seed-add",
                r#type: "button",
                title: "{label}",
                aria_label: "{label}",
                aria_haspopup: "menu",
                aria_expanded: "{open()}",
                aria_busy: busy,
                disabled: busy,
                onclick: move |_| open.toggle(),
                Icon { glyph: Glyph::Plus }
            }
            if open() {
                div { class: "pane-menu-backdrop", onclick: move |_| open.set(false) }
                div { class: "pane-menu-list",
                    role: "menu",
                    aria_label: "{label}",
                    // An item's press bubbles here once it has run.
                    onclick: move |_| open.set(false),
                    {items(("pane-menu-item", Some("menuitem")))}
                }
            }
        }
    }
}

/// Whether the + lists it among the keys: a post-quantum key, or a key's
/// own wallet (the Ed25519 key's, an ML-DSA-44 key's), which is named by
/// its scheme.
pub(in crate::ui) fn is_key_offer(what: Addable) -> bool {
    match what {
        Addable::Key(_) | Addable::Wallet(SeedKind::Key | SeedKind::TypedSigner { .. }) => true,
        Addable::Wallet(SeedKind::Signer | SeedKind::Vector { .. }) => false,
    }
}

/// What a + item among the keys says for a pointer resting on it.
pub(in crate::ui) fn key_offer_title(what: Addable) -> &'static str {
    match what {
        Addable::Key(scheme) | Addable::Wallet(SeedKind::TypedSigner { scheme })
            if wallet_core::TYPED_SIGNER_SCHEMES.contains(&scheme) =>
        {
            "Add this key, made from the account's recovery phrase, and its wallet at the address it signs for itself. It makes nothing on chain."
        }
        Addable::Key(_) => {
            "Add this key, made from the account's recovery phrase. It makes nothing on chain."
        }
        Addable::Wallet(_) => {
            "Add the wallet of the Ed25519 key, made from the account's recovery phrase"
        }
    }
}

/// What the chain has where the wallet of `kind` would be, as a + item's
/// end says it.
fn status_chip(read: Option<&StatusRead>, reading: bool, kind: SeedKind) -> Element {
    match read {
        Some(StatusRead::Read(found)) => match status_words(found, kind) {
            Some((words, care, why)) => rsx! {
                span {
                    class: if care { "chip warn" } else { "add-kind-status" },
                    title: why,
                    "{words}"
                }
            },
            None => rsx! {},
        },
        Some(StatusRead::Failed(why)) => rsx! {
            span { class: "add-kind-status", title: "{why}", "not read" }
        },
        None if reading => rsx! {
            span { class: "add-kind-status", "reading…" }
        },
        None => rsx! {},
    }
}

/// Under a card's header: the Add under way at its number, and why the last
/// one was refused. Shown collapsed or not, since the person just asked.
#[component]
pub(in crate::ui) fn NumberWork(seed: SeedId, index: u32) -> Element {
    let work = use_context::<SeedWork>();
    let adding = (work.adding)().get(&(seed, index)).copied();
    let error = (work.errors)().get(&(seed, index)).cloned();
    let (what, slow) = match adding {
        Some(Adding::Kind(SeedKind::Key)) => (
            Some("Adding the wallet of its Ed25519 key…".to_string()),
            false,
        ),
        Some(Adding::Kind(SeedKind::Signer)) => {
            (Some("Adding its programmatic signer…".to_string()), false)
        }
        Some(Adding::Kind(kind @ SeedKind::Vector { scheme })) => (
            Some(format!("Adding the {} wallet…", kind.label())),
            scheme.is_stateful(),
        ),
        Some(Adding::Kind(SeedKind::TypedSigner { scheme })) => (
            Some(format!("Adding the wallet of its {} key…", scheme.label())),
            false,
        ),
        Some(Adding::Key(scheme)) if wallet_core::TYPED_SIGNER_SCHEMES.contains(&scheme) => (
            Some(format!("Adding the {} key and its wallet…", scheme.label())),
            false,
        ),
        Some(Adding::Key(scheme)) => (
            Some(format!("Adding the {} key…", scheme.label())),
            scheme.is_stateful(),
        ),
        // A sub-account says so on its account's card.
        Some(Adding::Sub) | None => (None, false),
    };
    rsx! {
        if let Some(what) = what {
            p { class: "muted seed-note", role: "status",
                "{what}"
                if slow {
                    " Making its keys. This takes a few seconds."
                }
            }
        }
        if let Some(error) = error {
            p { class: "error seed-note", role: "alert", "{error}" }
        }
    }
}
