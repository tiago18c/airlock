//! One hot, offline or hardware wallet on the Wallets pane.

use super::*;

/// One hot, offline or hardware wallet on the Wallets pane.
#[component]
pub(in crate::ui) fn WalletRow(
    wallet: WalletSummary,
    current: bool,
    /// What holds an entry of the list, beside its name: "key", "offline",
    /// "hardware". `None` for a wallet listed under its account.
    #[props(default)]
    chip: Option<String>,
    /// It is the default wallet of its account or sub-account.
    #[props(default)]
    is_default: bool,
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
    let show_on_device = on_device.and(pubkey);
    let send_title = "Send SOL or a token from this wallet";
    let send = move |_| {
        session.open_send(SendOpen {
            from: Some(id),
            ..SendOpen::default()
        })
    };
    let buttons = rsx! {
        if phone && can_send {
            WalletSend { send_title, on_send: send }
        }
        if let Some(address) = show_on_device {
            button { class: "sm",
                title: "Show this address on the device, to check it against the one on this screen",
                onclick: move |_| crate::actions::device::show_on_device(session, address),
                "Show on device"
            }
        }
    };

    rsx! {
        li { class: "wallet-row",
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
                        if is_default {
                            crate::ui::wallets::seeds::DefaultChip {}
                        }
                        if current {
                            CurrentChip {}
                        }
                    },
                    if phone {
                        if can_send || show_on_device.is_some() {
                            WalletFoot {
                                balance: rsx! {
                                    if can_send {
                                        WalletBalance { lamports, send_title, on_send: send }
                                    }
                                },
                                {buttons.clone()}
                            }
                        }
                    } else if can_send {
                        WalletBalance { lamports, send_title, on_send: send }
                    }
                }
                div { class: "wallet-end",
                    div { class: "btn-row wallet-side",
                        if !phone {
                            {buttons}
                        }
                        WalletRowMenu { wallet: dialogs_of, dialogs: !can_sign,
                            on_remove: move |_| {
                                session.when_unlocked("Unlock the vault to remove a wallet from it.", move || confirm_open.set(true));
                            },
                        }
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
        }
        ConfirmRemoveModal {
            open: confirm_open,
            label: label.clone(),
            require_label: can_sign,
            lede: if can_sign {
                "This deletes the signer key from this device. The app does not keep a copy, so the key cannot be recovered after removal. Any programmatic signer or multisig that used it loses that setting. Its address stays in the address book as a plain address, which no key here signs for.".to_string()
            } else {
                "This removes the wallet from this device. No key is stored here, so none is lost. Its address stays in the address book.".to_string()
            },
            on_confirm: move |_| session.remove_wallet(id).is_ok(),
        }
    }
}
