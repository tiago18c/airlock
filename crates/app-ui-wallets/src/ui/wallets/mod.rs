use super::lock::VaultUnlock;
use crate::state::forms::{AddWalletMode, SendOpen, WalletForm};
use crate::state::session::{Session, WalletSummary};
use crate::ui::wallets::kinds::{
    CurrentChip, ExportKeysModal, HardwareForm, KeyImportForm, OfflineForm, ProgrammaticForm,
    SquadsForm, VectorForm, WalletRowMenu,
};
use crate::ui::Empty;
use crate::ui::{format_sol, ActionSheet, AddressHeader, CopyButton, Glyph, Icon, PaneMenu};
use dioxus::prelude::*;
use solana_pubkey::Pubkey;
use wallet_core::{
    Category, DerivedAccount, NewSigner, WalletClass, DERIVE_BATCH, SOLANA_PATH_TEMPLATE,
};
use zeroize::Zeroize;

mod add_modal;
mod add_state;
mod confirm_remove;
pub mod kinds;
mod rename;
mod row;
mod seed_import;
mod seed_new;
pub(in crate::ui) mod seeds;

pub(in crate::ui) use add_modal::*;
pub(in crate::ui) use add_state::*;
pub(in crate::ui) use confirm_remove::*;
pub(in crate::ui) use rename::*;
pub(in crate::ui) use row::*;
pub(in crate::ui) use seed_import::*;
pub(in crate::ui) use seed_new::*;

/// Why a change to a wallet's settings asks for the password: they are kept
/// in the vault.
pub(in crate::ui) const CHANGE_WALLET: &str = "Unlock the vault to change this wallet's settings.";

#[component]
pub fn WalletsPanel() -> Element {
    let session = use_context::<Session>();
    kinds::use_vector_reads(&(session.wallets)().summaries);
    if !session.is_initialized() {
        return rsx! { VaultUnlock { show_skip: false } };
    }
    let locked = !session.is_unlocked();
    let form = session.forms.wallet;
    let mut modal_open = form.modal_open;
    let mut export_open = use_signal(|| false);
    let view = (session.wallets)();
    let all = view.summaries.clone();
    let current = session.selected_wallet();
    seeds::SeedWork::provide();
    seeds::use_collapsed_store();
    // One list, in the order entries were added: accounts, with their
    // wallets under them, beside multisigs and standalone wallets. A signer
    // or a Vector wallet a key here controls is listed under that key.
    let entries = seeds::entries(&all, &view.seeds);
    // The filter offers the chips the list has, once it has two of them.
    let mut filter = use_signal(|| None::<seeds::Holder>);
    let present: Vec<seeds::Holder> = seeds::Holder::ALL
        .into_iter()
        .filter(|holder| entries.iter().any(|entry| entry.holder() == *holder))
        .collect();
    let chosen = filter().filter(|holder| present.contains(holder));
    let shown: Vec<seeds::Entry> = entries
        .into_iter()
        .filter(|entry| chosen.is_none_or(|holder| entry.holder() == holder))
        .collect();
    let phone = app_ui_kit::ui::use_phone_layout();
    // What reads the chain and sends is only offered in the online build.
    let online = crate::state::use_network().is_some();
    // Burn and close opens on the wallet in use, and picks another there.
    let first_wallet = current.or_else(|| all.first().map(|wallet| wallet.id));

    // The pane's less used actions. A wider screen lists them in a menu
    // under the three lines. On a phone that menu would cover the first
    // card, so the three lines open a bottom sheet with the same rows, as a
    // card's three dots do: see `ActionSheet`.
    let mut pane_sheet_open = use_signal(|| false);
    let (item_class, item_role) = if phone {
        ("more-item", None)
    } else {
        ("pane-menu-item", Some("menuitem"))
    };
    let pane_actions = rsx! {
        button { class: item_class,
            role: item_role,
            title: "Show the public keys of wallets here, for another device to add them",
            onclick: move |_| export_open.set(true),
            Icon { glyph: Glyph::Export }
            "Export public keys"
        }
        if online {
            button { class: item_class,
                role: item_role,
                title: "Move everything a wallet holds to another address: to rotate a key, or to move to a programmatic signer, a Vector account or a multisig",
                onclick: move |_| session.open_migrate(current),
                Icon { glyph: Glyph::Migrate }
                "Migrate wallet"
            }
            button { class: item_class,
                role: item_role,
                title: "Burn and close a wallet's token accounts, to get their rent back",
                onclick: move |_| {
                    if let Some(wallet) = first_wallet {
                        session.open_cleanup(wallet);
                    }
                },
                Icon { glyph: Glyph::Coin }
                "Manage tokens"
            }
        }
    };

    rsx! {
        section { class: "page",
            div { class: "stack",
                div { class: "pane-head",
                    div {
                        h2 { "Wallets" }
                    }
                    div { class: "btn-row",
                        button { class: "primary",
                            onclick: move |_| {
                                session.when_unlocked("Unlock the vault to add a wallet to it.", move || modal_open.set(true));
                            },
                            Icon { glyph: Glyph::Plus }
                            "Add wallet"
                        }
                        if !all.is_empty() && phone {
                            button { class: "icon-btn",
                                title: "More wallet actions",
                                aria_label: "More wallet actions",
                                aria_haspopup: "dialog",
                                onclick: move |_| pane_sheet_open.set(true),
                                Icon { glyph: Glyph::Menu }
                            }
                        } else if !all.is_empty() {
                            PaneMenu { label: "More wallet actions", {pane_actions.clone()} }
                        }
                    }
                }
                p { class: "warn",
                    "Airlock is experimental. Vector wallets and programmatic signers work on devnet only: do not send mainnet funds to their addresses."
                }
                if locked {
                    crate::ui::lock::LockedNote {}
                }

                if all.is_empty() {
                    Empty {
                        glyph: Glyph::Wallet,
                        text: "No wallets yet. Add one that exists, by its key or its address, or create a new one.",
                    }
                }

                if present.len() > 1 {
                    div { class: "chip-row wallet-filter", role: "group", aria_label: "Filter",
                        button {
                            class: if chosen.is_none() { "tab on" } else { "tab" },
                            onclick: move |_| filter.set(None),
                            "All"
                        }
                        for holder in present.clone() {
                            button {
                                class: if chosen == Some(holder) { "tab on" } else { "tab" },
                                key: "{holder.word()}",
                                title: holder.title(),
                                onclick: move |_| filter.set(Some(holder)),
                                "{holder.word()}"
                            }
                        }
                    }
                }

                ul { class: "tree wallet-list",
                    for entry in shown {
                        match entry {
                            seeds::Entry::Account(account) => rsx! {
                                seeds::AccountEntry { key: "{account.seed.id}", account, current }
                            },
                            seeds::Entry::Wallet { wallet, under } if under.is_empty() => rsx! {
                                seeds::WalletEntry {
                                    key: "{wallet.id}",
                                    current: current == Some(wallet.id),
                                    chip: Some(seeds::chip_of(&wallet)),
                                    wallet: *wallet,
                                }
                            },
                            // A key with the signers and Vector wallets it
                            // controls: one card, the key's row its head and
                            // what it controls inside.
                            seeds::Entry::Wallet { wallet, under } => rsx! {
                                seeds::WalletEntry {
                                    key: "{wallet.id}",
                                    current: current == Some(wallet.id),
                                    chip: Some(seeds::chip_of(&wallet)),
                                    nested: rsx! {
                                        ul { class: "tree seed-body",
                                            aria_label: "Controlled by {wallet.label}",
                                            for nested in under {
                                                seeds::WalletEntry {
                                                    key: "{nested.id}",
                                                    current: current == Some(nested.id),
                                                    wallet: nested,
                                                }
                                            }
                                        }
                                    },
                                    wallet: (*wallet).clone(),
                                }
                            },
                        }
                    }
                }
            }
        }
        ActionSheet { open: pane_sheet_open, title: "All wallets", label: "More wallet actions",
            {pane_actions}
        }
        if modal_open() {
            AddWalletModal {}
        }
        if export_open() {
            ExportKeysModal { on_close: move |_| export_open.set(false) }
        }
    }
}

/// A wallet's SOL balance and the small button that sends from it. Shown only
/// where balances are: the online build. What a balance is worth belongs to
/// Portfolio, not here.
///
/// A phone draws Send with the card's other buttons instead, as
/// [`WalletSend`], on the balance's line: see [`WalletFoot`].
#[component]
pub(in crate::ui) fn WalletBalance(
    lamports: Option<u64>,
    send_title: &'static str,
    /// Why the wallet cannot send now, if it cannot: Send is disabled and
    /// its title says why.
    #[props(default)]
    cannot_send: Option<&'static str>,
    on_send: EventHandler<()>,
) -> Element {
    let phone = app_ui_kit::ui::use_phone_layout();
    if phone && lamports.is_none() {
        return rsx! {};
    }
    rsx! {
        div { class: "wallet-balance",
            if let Some(lamports) = lamports {
                span { class: "balance", "{format_sol(lamports)}" }
            }
            // A small bordered button, as on a phone and as the card's
            // other buttons are: one weight for a card's actions.
            if !phone {
                WalletSend { send_title, cannot_send, on_send }
            }
        }
    }
}

/// The last line of a wallet card on a phone: the balance at its left and
/// the card's buttons (`children`: Send, then Proposals or Show on device)
/// at its right, so a card is three lines high and more of them fit a
/// screen. The buttons drop under the balance, still on the right, where
/// the line has no room for both. The three dots sit on the name's line.
#[component]
pub(in crate::ui) fn WalletFoot(balance: Element, children: Element) -> Element {
    rsx! {
        div { class: "wallet-foot",
            {balance}
            div { class: "btn-row wallet-buttons", {children} }
        }
    }
}

/// Send, drawn as a card's other buttons are: first in them on a phone,
/// beside the balance elsewhere (see [`WalletBalance`]). On a wallet's line
/// of an account's card, a phone's width draws it as its icon alone, so the
/// line's chips, balance and buttons fit one line: its word stays its
/// accessible name, and its title says what it does.
#[component]
pub(in crate::ui) fn WalletSend(
    send_title: &'static str,
    /// As on [`WalletBalance`].
    #[props(default)]
    cannot_send: Option<&'static str>,
    on_send: EventHandler<()>,
) -> Element {
    rsx! {
        button { class: "sm wallet-send",
            title: cannot_send.unwrap_or(send_title),
            aria_label: "Send",
            disabled: cannot_send.is_some(),
            onclick: move |_| on_send.call(()),
            Icon { glyph: Glyph::Send }
            span { class: "wallet-send-word", "Send" }
        }
    }
}
