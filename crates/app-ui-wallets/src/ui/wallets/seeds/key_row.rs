//! A key of a number as one row of its card, with the wallets of that key
//! inside it (D27), and the dialog that asks whether to add a post-quantum
//! key's Vector wallet once it is added.
//!
//! A Falcon-512, XMSS or MAYO-2 key is not a wallet: it has no balance and
//! no Send, and is never a default wallet. It is shown by the SHA-256 of
//! its public key, in hex and in full ([`SchemeId::show_key`]): base58
//! would read as an address, and SOL sent to one would be lost.
//!
//! An ML-DSA-44 key is a wallet: the one at the address it signs for
//! itself (`SeedKind::TypedSigner`, SIMD-0759), added with the key. That
//! wallet's line is the key's, so the key has no line of its own, and what
//! a key's line offers (Copy public key, removing the key) is in that
//! wallet's menu. Only on a device without its account's recovery phrase,
//! which has the key and not its wallet, does the key keep a line: it
//! shows that address.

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

/// What names a key on its own line, and a copy button that copies all of
/// it: the SHA-256 of its public key, or for an ML-DSA-44 key the address
/// it signs for itself, as a wallet's line shows an address.
#[component]
fn KeyHash(scheme: SchemeId, public: Vec<u8>, #[props(default)] full: bool) -> Element {
    let phone = crate::ui::use_phone_layout();
    if let Some(address) = scheme.key_address(&public) {
        return rsx! {
            if phone && !full {
                crate::ui::CopyAddress { pubkey: address }
            } else {
                div { class: "addr-full",
                    code { class: "mono", title: "{scheme.shown_key_is()}", "{address}" }
                    CopyButton { text: address.to_string() }
                }
            }
        };
    }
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
/// post-quantum key with no wallet, what names it: [`KeyHash`]), and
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
                                    title: if wallet_core::TYPED_SIGNER_SCHEMES.contains(&row.scheme) {
                                        format!("{name}: the address it signs for itself. Its wallet is on the device that holds its account's recovery phrase.")
                                    } else {
                                        format!("{name}: the SHA-256 of its public key. It is no address.")
                                    },
                                }], false)}
                            },
                        }
                    }
                }
            }
        }
    }
}

/// A post-quantum key's own line: its chips, what names it ([`KeyHash`]),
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
                title: crate::ui::wallets::kinds::COPY_KEY_TITLE,
                onclick: move |_| {
                    let _ = app_ui_kit::platform::copy_text(&hex_key);
                },
                Icon { glyph: Glyph::Copy }
                span { "Copy public key" }
            }
            if held && !locked {
                button { class: "{class} danger",
                    role,
                    disabled: vector,
                    title: if vector {
                        "Its Vector wallet is here. Remove that wallet first."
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

/// What the dialog that follows a key just added says of it and of its
/// Vector wallet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) struct VectorOffer {
    pub title: String,
    /// What was added.
    pub lede: String,
    /// What names it, above the hash or the address.
    pub named_by: &'static str,
    /// What the button that copies that says.
    pub copy: &'static str,
    /// What a Vector wallet of it is for.
    pub vector: String,
}

/// [`VectorOffer`] for the `scheme` key of `name` (an account or a
/// sub-account, as its card names it). An ML-DSA-44 key was added with its
/// wallet, and is named by that wallet's address.
pub(in crate::ui) fn vector_offer(scheme: SchemeId, name: &str) -> VectorOffer {
    let label = scheme.label();
    if wallet_core::TYPED_SIGNER_SCHEMES.contains(&scheme) {
        return VectorOffer {
            title: format!("{label} wallet added"),
            lede: format!(
                "The {label} key of {name} is added, with its wallet at the address it signs for itself. Adding it made nothing on chain."
            ),
            named_by: "Address",
            copy: "Copy its address",
            vector: format!(
                "No public network takes {label} signatures by themselves yet ({}), so that wallet acts only on a custom network. A Vector wallet is an account on chain that this key controls, at another address: it holds funds, and this key signs for it.",
                wallet_core::TYPED_SIGNER_PROPOSAL
            ),
        };
    }
    VectorOffer {
        title: format!("{label} key added"),
        lede: format!("The {label} key of {name} is added. Adding it made nothing on chain."),
        named_by: "SHA-256 of its public key",
        copy: "Copy the SHA-256 of its public key",
        vector: format!(
            "The chain cannot check {label} signatures by itself yet. A Vector wallet is an account on chain that this key controls: it holds funds, and this key signs for it."
        ),
    }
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
    let offer = vector_offer(scheme, &name);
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
                    h3 { id: "vector-ask-title", "{offer.title}" }
                    p { class: "lede", "{offer.lede}" }
                    if let Some(public) = public {
                        div { class: "vector-ask-key",
                            div { class: "vector-ask-key-head",
                                span { class: "chip kind", "{scheme.label()}" }
                                span { class: "key-hash-label", "{offer.named_by}" }
                                span {
                                    onmounted: move |evt| keep(0, evt.data()),
                                    onfocusin: move |_| at.set(0),
                                    CopyButton { text: scheme.show_key(&public), label: offer.copy }
                                }
                            }
                            {
                                let shown = scheme.show_key(&public);
                                // An address is one line; a hash is two halves.
                                let (start, end) = match scheme.key_address(&public) {
                                    Some(_) => (shown.as_str(), ""),
                                    None => shown.split_at(shown.len() / 2),
                                };
                                rsx! {
                                    code { class: "mono vector-ask-hash",
                                        span { "{start}" }
                                        if !end.is_empty() {
                                            span { "{end}" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    p { "{offer.vector}" }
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
