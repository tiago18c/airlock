//! One hot, offline or hardware wallet on the Wallets pane.

use super::seeds::LineChip;
use super::*;
use crate::ui::{NoteTip, NoteTone};

/// Why a wallet that keeps the wrong key for its address cannot send, and
/// what the person does about it.
const WRONG_KEY: &str =
    "Cannot sign: its passphrase was saved without its spaces. Add it again with the exact passphrase.";

/// One hot, offline or hardware wallet on the Wallets pane.
#[component]
pub(in crate::ui) fn WalletRow(
    wallet: WalletSummary,
    current: bool,
    /// What holds an entry of the list, beside its name: "key", "offline",
    /// "hardware". `None` for a wallet listed under its account.
    #[props(default)]
    chip: Option<String>,
    /// On an account's card: the chips its line leads with, and the row is
    /// one line ([`WalletLine`]).
    #[props(default)]
    compact: Option<Vec<LineChip>>,
    /// Inside the card, under its head: the wallets its key controls.
    #[props(default)]
    nested: Option<Element>,
) -> Element {
    let session = use_context::<Session>();
    let id = wallet.id;
    let can_sign = wallet.class == WalletClass::Hot;
    let pubkey = wallet.address;
    let tags = wallet.tags.clone();
    let label = wallet.label.clone();
    let show_balances = crate::state::use_network().is_some();
    let lamports = show_balances
        .then(|| pubkey.and_then(|pk| (session.book)().get(&pk).and_then(|e| e.lamports)))
        .flatten();
    let on_device = wallet.on_device;
    let dialogs_of = wallet.clone();
    let mut confirm_open = use_signal(|| false);
    // A phone shortens the address to one line, puts the balance and the
    // card's buttons on one line under it, and the three dots on the
    // name's line: see [`WalletFoot`].
    let phone = app_ui_kit::ui::use_phone_layout();
    let can_send = show_balances && pubkey.is_some();
    // A typed signer on a network that does not take its signatures: a
    // note, no balance and Send disabled, as every wallet that cannot act.
    let typed_note = show_balances
        .then(|| super::kinds::typed_cannot_act(wallet.typed_signer.as_ref(), &session.cluster()))
        .flatten();
    let cannot_send = match typed_note {
        _ if wallet.wrong_key => Some(WRONG_KEY),
        Some(_) => Some(super::kinds::TYPED_CANNOT_SEND),
        None => None,
    };
    let lamports = lamports.filter(|_| typed_note.is_none());
    let notes = rsx! {
        if wallet.wrong_key {
            NoteTip { label: "It cannot sign", text: WRONG_KEY, tone: NoteTone::Warn }
        }
        if let Some(text) = typed_note {
            NoteTip { label: super::kinds::TYPED_CANNOT_ACT, text, tone: NoteTone::Warn }
        }
    };
    let show_on_device = on_device.and(pubkey);
    let send = move |_| {
        session.open_send(SendOpen {
            from: Some(id),
            ..SendOpen::default()
        })
    };
    let buttons = rsx! {
        if phone && can_send {
            WalletSend { cannot_send, on_send: send }
        }
        if let Some(address) = show_on_device {
            button { class: "sm",
                title: "Show this address on the device, to check it against the one on this screen",
                onclick: move |_| crate::actions::device::show_on_device(session, address),
                "Show on device"
            }
        }
    };

    let remove = move |_| {
        session.when_unlocked("Unlock to remove this wallet.", move || {
            confirm_open.set(true)
        });
    };
    let confirm = rsx! {
        ConfirmRemoveModal {
                open: confirm_open,
                label: label.clone(),
                require_label: can_sign,
                lede: if can_sign {
                    "Deletes this key from this device. No copy is kept, so it cannot be recovered. Programmatic signers and multisigs that use it lose it. Its address stays in the address book.".to_string()
                } else {
                    "Removes the wallet from this device. Its address stays in the address book.".to_string()
                },
                on_confirm: move |_| session.remove_wallet(id).is_ok(),
            }
    };
    let group_class = if nested.is_some() {
        "wallet-row wallet-group"
    } else {
        "wallet-row"
    };
    if let Some(chips) = compact {
        return rsx! {
            WalletLine {
                chips,
                label: label.clone(),
                pubkey,
                lamports,
                show_balance: can_send,
                notes,
                buttons: rsx! {
                    if can_send {
                        WalletSend { cannot_send, on_send: send }
                    }
                    if let Some(address) = show_on_device {
                        button { class: "sm",
                            title: "Show this address on the device, to check it against the one on this screen",
                            onclick: move |_| crate::actions::device::show_on_device(session, address),
                            "Show on device"
                        }
                    }
                    WalletRowMenu { wallet: dialogs_of, dialogs: !can_sign, on_remove: remove }
                },
            }
            {confirm}
        };
    }

    rsx! {
        li { class: group_class,
            div { class: "wallet-head wallet-card-head",
                AddressHeader {
                    pubkey,
                    title: label.clone(),
                    category: Category::Wallet(wallet.class.into()),
                    subtitle: String::new(),
                    short: phone,
                    title_after: rsx! {
                        if let Some(chip) = chip {
                            span { class: "chip kind", "{chip}" }
                        }
                        if current {
                            CurrentChip {}
                        }
                        {notes}
                    },
                    if phone {
                        if can_send || show_on_device.is_some() {
                            WalletFoot {
                                balance: rsx! {
                                    if can_send {
                                        WalletBalance { lamports, cannot_send, on_send: send }
                                    }
                                },
                                {buttons.clone()}
                            }
                        }
                    } else if can_send {
                        WalletBalance { lamports, cannot_send, on_send: send }
                    }
                }
                div { class: "wallet-end",
                    div { class: "btn-row wallet-side",
                        if !phone {
                            {buttons}
                        }
                        WalletRowMenu { wallet: dialogs_of, dialogs: !can_sign, on_remove: remove }
                    }
                }
            }
            if !tags.is_empty() {
                div { class: "chip-row",
                    for tag in tags {
                        span { class: "chip", key: "{tag}", "{tag}" }
                    }
                }
            }
            if let Some(nested) = nested {
                {nested}
            }
        }
        {confirm}
    }
}

/// A wallet's line on an account's or a sub-account's card, the one
/// component every such line is drawn with: the chips it leads with in
/// place of its name, which is the line's name for a screen reader; its
/// notes; its address with copy; its balance; then its buttons. The item
/// around it is its row's ([`super::seeds::key_row::KeyRowItem`]) or its
/// own ([`super::seeds::CompactEntry`]).
#[component]
pub(in crate::ui) fn WalletLine(
    chips: Vec<LineChip>,
    label: String,
    pubkey: Option<Pubkey>,
    lamports: Option<u64>,
    /// The online build, where balances are.
    show_balance: bool,
    /// Its notes, as icons: see [`crate::ui::NoteTip`].
    #[props(default)]
    notes: Option<Element>,
    /// Send, the others, then its menu.
    buttons: Element,
    /// Under the line: what needs attention, such as a Vector account's step.
    #[props(default)]
    children: Element,
) -> Element {
    let phone = app_ui_kit::ui::use_phone_layout();
    rsx! {
        div { class: "compact-wallet", role: "group", aria_label: "{label}",
            div { class: "compact-line",
                div { class: "compact-id",
                    div { class: "compact-tags",
                        for chip in chips {
                            span { class: "chip kind", key: "{chip.word}", title: "{chip.title}", "{chip.word}" }
                        }
                        if let Some(notes) = notes {
                            {notes}
                        }
                    }
                    if let Some(pubkey) = pubkey {
                        if phone {
                            crate::ui::CopyAddress { pubkey }
                        } else {
                            div { class: "addr-full",
                                code { class: "mono", "{pubkey}" }
                                CopyButton { text: pubkey.to_string() }
                            }
                        }
                    }
                }
                div { class: "compact-end",
                    if show_balance {
                        if let Some(lamports) = lamports {
                            span { class: "balance", "{format_sol(lamports)}" }
                        }
                    }
                    div { class: "btn-row wallet-side", {buttons} }
                }
            }
            {children}
        }
    }
}
