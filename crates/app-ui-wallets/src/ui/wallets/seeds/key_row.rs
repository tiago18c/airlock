//! A key of a number as one row of its card, with the wallets of that key
//! inside it (D27), and the dialog that asks whether to add a post-quantum
//! key's Vector wallet once it is added.
//!
//! A post-quantum key is not a wallet: it has no balance and no Send, and
//! is never a default wallet. It is shown by the SHA-256 of its public key,
//! in hex and in full ([`SchemeId::show_key`]): base58 would read as an
//! address, and SOL sent to one would be lost. An ML-DSA-44 key can be made
//! a wallet of its own (`SeedKind::TypedSigner`, SIMD-0759), which then
//! heads its row with its address; the key's line, by its hash, stays
//! under it.

use super::number::{add_wallet, number_name, sub_label_of};
use super::*;
use std::rc::Rc;

/// `hash` cut in the middle for a phone: its first and last 8 digits.
pub(in crate::ui) fn short_hash(hash: &str) -> String {
    match (
        hash.get(..8),
        hash.len().checked_sub(8).and_then(|at| hash.get(at..)),
    ) {
        (Some(start), Some(end)) if hash.len() > 20 => format!("{start}…{end}"),
        _ => hash.to_string(),
    }
}

/// A key's hash with what it is, and a copy button that copies all of it.
#[component]
fn KeyHash(scheme: SchemeId, public: Vec<u8>, #[props(default)] full: bool) -> Element {
    let phone = crate::ui::use_phone_layout();
    let hash = scheme.show_key(&public);
    let shown = if phone && !full {
        short_hash(&hash)
    } else {
        hash.clone()
    };
    let what = scheme.shown_key_is();
    rsx! {
        div { class: "addr-full key-hash",
            span { class: "key-hash-label", title: "{what}. It is no address: nothing can be sent to it.", "SHA-256" }
            // In full it is already all there; shortened, the tip has it.
            code { class: "mono", title: (shown != hash).then(|| format!("{what}: {hash}")), "{shown}" }
            CopyButton { text: hash.clone(), label: "Copy the SHA-256 of its public key" }
        }
    }
}

/// One key of a number, as one item of its card: its header line, led by
/// the key's scheme, shows the wallet that stands for the key (or for a
/// post-quantum key with no wallet, the SHA-256 of its public key), and
/// under it, the key's other wallets, each a line led by its own chip. A
/// folded card keeps only the header.
#[component]
pub(in crate::ui) fn KeyRowItem(
    seed: SeedId,
    account_label: String,
    index: u32,
    row: KeyRowView,
    /// Its Vector wallet was closed from here, and is not added again.
    closed: bool,
    /// This device holds the account's seed.
    held: bool,
    /// Only the header line.
    folded: bool,
) -> Element {
    let session = use_context::<Session>();
    let sub_label = sub_label_of(&(session.wallets)().seeds, seed, index);
    let name = format!(
        "{} key of {}",
        row.scheme.label(),
        number_name(&account_label, index, sub_label.as_deref())
    );
    let head = row.head().map(|(_, wallet)| wallet.clone());
    let inside = if folded { Vec::new() } else { row.inside() };
    let vector = row
        .wallets
        .iter()
        .any(|(kind, _)| matches!(kind, SeedKind::Vector { .. }));
    let own = row
        .wallets
        .iter()
        .any(|(kind, _)| matches!(kind, SeedKind::TypedSigner { .. }));
    let line = |chips: Vec<LineChip>, offer_add: bool| {
        row.public.clone().map(|public| {
            rsx! {
                KeyLine {
                    seed,
                    account_label: account_label.clone(),
                    index,
                    scheme: row.scheme,
                    public,
                    chips,
                    name: name.clone(),
                    vector,
                    own,
                    closed,
                    held,
                    offer_add,
                }
            }
        })
    };
    rsx! {
        li { class: "wallet-row wallet-compact key-row", aria_label: "{name}",
            if let Some(wallet) = head {
                CompactLine { wallet, chips: row.head_chips() }
            } else {
                {line(row.head_chips(), true)}
            }
            if !inside.is_empty() {
                div { class: "key-row-inside",
                    for line_of in inside {
                        match line_of {
                            RowLine::Wallet { wallet, chips } => rsx! {
                                CompactLine { key: "{wallet.id}", wallet: *wallet, chips }
                            },
                            RowLine::Key => rsx! {
                                {line(vec![LineChip {
                                    word: row.scheme.label().into(),
                                    title: format!("{name}: the SHA-256 of its public key. It is no address."),
                                }], false)}
                            },
                        }
                    }
                }
            }
        }
    }
}

/// A post-quantum key's own line: its chips, the SHA-256 of its public key,
/// and where its Vector wallet can be added and is not here, a button that
/// adds it; then its menu (Copy public key, Remove key).
#[component]
fn KeyLine(
    seed: SeedId,
    account_label: String,
    index: u32,
    scheme: SchemeId,
    public: Vec<u8>,
    chips: Vec<LineChip>,
    /// "Falcon-512 key of Treasury".
    name: String,
    /// Its Vector wallet is here.
    vector: bool,
    /// Its own wallet is here: the address the key signs for itself.
    own: bool,
    /// Its Vector wallet was closed from here, and is not added again.
    closed: bool,
    /// This device holds the account's seed.
    held: bool,
    /// Offer "Add Vector wallet" where it can be added.
    offer_add: bool,
) -> Element {
    let session = use_context::<Session>();
    let work = use_context::<SeedWork>();
    let network = crate::state::use_network();
    let locked = !session.is_unlocked();
    let kind = SeedKind::Vector { scheme };
    let offered = kinds_offered().contains(&kind);
    let busy = (work.adding)().contains_key(&(seed, index));
    let hex_key = hex::encode(&public);
    let can_add = offer_add && offered && !vector && !closed && held && !locked;
    let label = account_label.clone();
    let add_vector = move |_| {
        add_wallet(session, work, network, seed, label.clone(), index, kind);
    };
    let remove = move |_| {
        let at = (seed, index);
        work.set_error(at, None);
        if let Err(err) = session.remove_key(seed, index, scheme) {
            work.set_error(at, Some(crate::actions::sentence(err)));
        }
    };
    let items = move |(class, role): (&'static str, Option<&'static str>)| {
        let hex_key = hex_key.clone();
        rsx! {
            button { class,
                role,
                title: "Copy the whole public key, in hex: what a Vector wallet's \"A key held elsewhere\" takes",
                onclick: move |_| {
                    let _ = app_ui_kit::platform::copy_text(&hex_key);
                },
                Icon { glyph: Glyph::Copy }
                span { "Copy public key" }
            }
            if held && !locked {
                button { class: "{class} danger",
                    role,
                    disabled: vector || own,
                    title: if vector {
                        "Its Vector wallet is here. Remove that wallet first."
                    } else if own {
                        "The key's own wallet is here. Remove that wallet first."
                    } else {
                        "Remove this key from this device. It can be added again from the same recovery phrase, and is the same key."
                    },
                    onclick: remove,
                    Icon { glyph: Glyph::Trash }
                    span { "Remove key" }
                }
            }
        }
    };
    rsx! {
        div { class: "compact-wallet key-line", role: "group", aria_label: "{name}",
            div { class: "compact-line",
                div { class: "compact-id",
                    div { class: "compact-tags",
                        for chip in chips {
                            span { class: "chip kind", key: "{chip.word}", title: "{chip.title}", "{chip.word}" }
                        }
                    }
                    KeyHash { scheme, public: public.clone() }
                }
                div { class: "compact-end",
                    div { class: "btn-row wallet-side",
                        if can_add {
                            button { class: "sm",
                                r#type: "button",
                                disabled: busy,
                                title: "Add the Vector wallet of this key: an account on chain that it controls",
                                onclick: add_vector,
                                "Add Vector wallet"
                            }
                        }
                        RowMenu { title: name.clone(), items }
                    }
                }
            }
        }
    }
}

/// What the chain had at the Vector wallet's address of a key, in a
/// sentence, from a read of its number. `None` when the read says nothing
/// of it.
pub(in crate::ui) fn chain_sentence(read: &[KindStatus], kind: SeedKind) -> Option<String> {
    let status = read.iter().find(|status| status.kind == kind)?;
    let balance = (status.lamports > 0).then(|| crate::ui::format_sol(status.lamports));
    Some(match &status.vector {
        Some(VectorState::Ready { leaves_left, .. }) => {
            let mut words = String::from("That Vector wallet's account is on chain already");
            if let Some(left) = leaves_left {
                words.push_str(&format!(", with {left} leaves left"));
            }
            if let Some(balance) = balance {
                words.push_str(&format!(", and its address holds {balance}"));
            }
            words.push('.');
            words
        }
        Some(VectorState::PartWay { left, .. }) => {
            let mut words = format!(
                "That Vector wallet's account was begun, here or on another device, and {}",
                crate::ui::wallets::kinds::still_to_come(*left)
            );
            if let Some(balance) = balance {
                words.push_str(&format!(". Its address holds {balance}"));
            }
            words.push_str(". Once it is added, Initialize goes on with it.");
            words
        }
        Some(VectorState::Unusable(err)) => {
            format!("There is an account at that Vector wallet's address that this app cannot use: {err}")
        }
        Some(VectorState::Absent) | None => match balance {
            Some(balance) => {
                format!("That Vector wallet's address holds {balance} already, and its account is not created yet.")
            }
            None => "The chain has nothing at that Vector wallet's address yet.".to_string(),
        },
    })
}

/// Asked once a post-quantum key is added: the key, what a Vector wallet of it is for, what the chain has
/// where it would be, and Add Vector wallet or Not now. Escape, and a press
/// outside it, are Not now. Tab stays inside.
#[component]
pub(in crate::ui) fn VectorAskModal(ask: KeyAsk) -> Element {
    let session = use_context::<Session>();
    let work = use_context::<SeedWork>();
    let network = crate::state::use_network();
    let mut focus = use_signal(Vec::<Option<Rc<MountedData>>>::new);
    let mut at = use_signal(|| 2usize);
    let KeyAsk {
        seed,
        account_label,
        index,
        scheme,
    } = ask.clone();
    let public = session
        .seed_sub(seed, index)
        .and_then(|sub| sub.key(scheme).map(<[u8]>::to_vec));
    let kind = SeedKind::Vector { scheme };
    let key: NumberKey = (session.network_key(), seed, index);
    let read = (work.statuses)().get(&key).cloned();
    let reading = (work.reading)().contains(&key);
    // A read made before the key was in the list of the number says
    // nothing of its Vector wallet: read once more.
    let missing = public.is_some()
        && matches!(&read, Some(StatusRead::Read(found)) if !found.iter().any(|status| status.kind == kind));
    let mut again = use_signal(|| false);
    let again_key = key.clone();
    use_effect(use_reactive!(|(missing, reading)| {
        if let Some(network) = network.filter(|_| missing && !reading && !*again.peek()) {
            again.set(true);
            work.read(network, again_key.clone());
        }
    }));
    let chain = match (network.is_some(), read) {
        (false, _) => None,
        (true, Some(StatusRead::Read(found))) => chain_sentence(&found, kind),
        (true, Some(StatusRead::Failed(why))) => {
            Some(format!("What the chain has there was not read: {why}"))
        }
        (true, None) if reading => Some("Reading what the chain has there…".to_string()),
        (true, None) => None,
    };
    let sub_label = sub_label_of(&(session.wallets)().seeds, seed, index);
    let name = number_name(&account_label, index, sub_label.as_deref());
    let own_label = Addable::Wallet(SeedKind::TypedSigner { scheme }).label();
    let not_now = move |_| work.ask(None);
    let label = account_label.clone();
    let add = move |_| {
        work.ask(None);
        add_wallet(session, work, network, seed, label.clone(), index, kind);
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
        div { class: "modal-backdrop", onclick: move |_| work.ask(None),
            div { class: "modal vector-ask",
                role: "dialog",
                aria_modal: "true",
                aria_labelledby: "vector-ask-title",
                onclick: move |evt| evt.stop_propagation(),
                onkeydown: move |evt: KeyboardEvent| {
                    if evt.key() == Key::Escape {
                        evt.prevent_default();
                        work.ask(None);
                    } else if evt.key() == Key::Tab {
                        evt.prevent_default();
                        cycle(evt.modifiers().shift());
                    }
                },
                div { class: "stack",
                    h3 { id: "vector-ask-title", "{scheme.label()} key added" }
                    p { class: "lede",
                        "The {scheme.label()} key of {name} is added. Adding it made nothing on chain."
                    }
                    if let Some(public) = public {
                        div { class: "vector-ask-key",
                            div { class: "vector-ask-key-head",
                                span { class: "chip kind", "{scheme.label()}" }
                                span { class: "key-hash-label", "SHA-256 of its public key" }
                                span {
                                    onmounted: move |evt| keep(0, evt.data()),
                                    onfocusin: move |_| at.set(0),
                                    CopyButton { text: scheme.show_key(&public), label: "Copy the SHA-256 of its public key" }
                                }
                            }
                            {
                                let hash = scheme.show_key(&public);
                                let (start, end) = hash.split_at(hash.len() / 2);
                                rsx! {
                                    code { class: "mono vector-ask-hash",
                                        span { "{start}" }
                                        span { "{end}" }
                                    }
                                }
                            }
                        }
                    }
                    p {
                        "The chain cannot check {scheme.label()} signatures by itself yet. A Vector wallet is an account on chain that this key controls: it holds funds, and this key signs for it."
                    }
                    if wallet_core::TYPED_SIGNER_SCHEMES.contains(&scheme) {
                        p { class: "muted",
                            "A proposal ({wallet_core::TYPED_SIGNER_PROPOSAL}) would let this key sign for an address of its own. No public network takes it yet. The + adds that wallet too, as {own_label}."
                        }
                    }
                    if let Some(chain) = chain {
                        p { class: "muted", role: "status", "{chain}" }
                    }
                    div { class: "btn-row",
                        button { class: "ghost",
                            r#type: "button",
                            onmounted: move |evt| keep(1, evt.data()),
                            onfocus: move |_| at.set(1),
                            onclick: not_now,
                            "Not now"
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
                            onclick: add,
                            "Add Vector wallet"
                        }
                    }
                }
            }
        }
    }
}
