//! Add-wallet form: a programmatic signer.

use super::*;
use wallet_core::{SeedId, SeedKind};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum AuthoritySource {
    /// A new key, made here and kept in the vault as a hot wallet.
    NewKey,
    /// A hot or offline wallet of this device.
    Wallet,
    /// A key kept on another device, by its address.
    Elsewhere,
    /// The key of an account of this vault, at one of its numbers. Nothing
    /// is typed: the session makes it from the account.
    Account,
}

/// Add-wallet form: a programmatic signer. When `creating`, its authority is
/// a key made here or a wallet of this device; otherwise a wallet of this
/// device or a key kept elsewhere. Nothing goes on chain here: the address
/// is derived from the authority key.
#[component]
pub fn ProgrammaticForm(creating: bool, on_done: EventHandler<()>) -> Element {
    let session = use_context::<Session>();
    let wallets = (session.wallets)().summaries.clone();
    let payer_wallets = payers(
        &wallets,
        crate::state::use_network().is_none(),
        &session.cluster(),
    );
    let key_wallets = keys(&wallets);
    let mut label = use_signal(String::new);
    let mut source = use_signal(|| {
        if creating {
            AuthoritySource::NewKey
        } else {
            AuthoritySource::Wallet
        }
    });
    let mut existing = use_signal(|| None::<WalletId>);
    let mut pasted = use_signal(String::new);
    let mut fee_payer = use_signal(|| None::<WalletId>);
    let mut error = use_signal(|| None::<String>);
    let seed = use_signal(|| None::<SeedId>);
    let sub = use_signal(|| 0u32);
    let mut busy = use_signal(|| false);
    let accounts_here = !session.seeds_here().is_empty();
    let pick = (source() == AuthoritySource::Account)
        .then(|| account_pick(session, seed(), sub()))
        .flatten();
    let signer_here = pick.as_ref().is_some_and(|pick| pick.has(SeedKind::Signer));

    let authority_preview = match source() {
        AuthoritySource::Account => pick
            .as_ref()
            .and_then(|pick| pick.open.as_ref())
            .map(|open| open.ed25519),
        AuthoritySource::NewKey => None,
        AuthoritySource::Wallet => existing()
            .and_then(|id| key_wallets.iter().find(|wallet| wallet.id == id))
            .and_then(|wallet| wallet.address),
        AuthoritySource::Elsewhere => Pubkey::from_str(pasted().trim()).ok(),
    };
    let address_preview =
        authority_preview.map(|authority| programmatic_signer_address(&authority));

    let save = move |_| {
        error.set(None);
        if busy() {
            return;
        }
        if source() == AuthoritySource::Account {
            let Some(pick) = account_pick(session, seed(), sub()) else {
                error.set(Some("Choose an account.".into()));
                return;
            };
            let kind = SeedKind::Signer;
            if pick.has(kind) {
                error.set(Some("This number already has its signer.".into()));
                return;
            }
            let typed = label().trim().to_string();
            let name = if typed.is_empty() {
                pick.default_label(kind)
            } else {
                typed
            };
            let payer = fee_payer();
            busy.set(true);
            spawn(async move {
                let added = session.open_kind(pick.seed, pick.sub, kind, &name).await;
                busy.set(false);
                match added {
                    Ok(ids) => {
                        // The signer is added last, after its Key.
                        if let Some(id) = ids.last().copied() {
                            if payer.is_some() {
                                let _ = session.update_wallet(id, |kind| kind.set_fee_payer(payer));
                            }
                            let _ = session.select_wallet(id);
                        }
                        on_done.call(());
                        crate::actions::network::start_refresh(session);
                    }
                    Err(err) => error.set(Some(err.to_string())),
                }
            });
            return;
        }
        let name = label().trim().to_string();
        if name.is_empty() {
            error.set(Some("Label is required.".into()));
            return;
        }
        let known = keys(&(session.wallets)().summaries.clone());
        let (authority, authority_wallet) = match source() {
            AuthoritySource::NewKey => {
                let key = KeypairSigner::new_random();
                let key_label = format!("{name} key");
                let wallet = WalletRecord::from_keypair_seed(key_label.clone(), key.seed_bytes());
                let id = wallet.id;
                let stored = session.add_signers(vec![NewSigner {
                    wallet,
                    pubkey: key.pubkey(),
                    label: key_label,
                    origin: Origin::Imported,
                }]);
                if let Err(err) = stored {
                    error.set(Some(err.to_string()));
                    return;
                }
                (key.pubkey(), Some(id))
            }
            AuthoritySource::Wallet => {
                let found = existing().and_then(|id| {
                    known
                        .iter()
                        .find(|wallet| wallet.id == id)
                        .and_then(|wallet| wallet.address.map(|address| (address, Some(id))))
                });
                match found {
                    Some(found) => found,
                    None => {
                        error.set(Some("Pick the wallet whose key is the authority.".into()));
                        return;
                    }
                }
            }
            AuthoritySource::Account => return,
            AuthoritySource::Elsewhere => match Pubkey::from_str(pasted().trim()) {
                // A wallet already here for that key is the one to sign through.
                Ok(authority) => (
                    authority,
                    known
                        .iter()
                        .find(|wallet| wallet.address == Some(authority))
                        .map(|wallet| wallet.id),
                ),
                Err(_) => {
                    error.set(Some("The authority address is not valid base58.".into()));
                    return;
                }
            },
        };
        let mut wallet = WalletRecord::programmatic(name, authority, authority_wallet);
        wallet.kind.set_fee_payer(fee_payer());
        let id = wallet.id;
        match session.add_contract_wallet(wallet) {
            Ok(()) => {
                let _ = session.select_wallet(id);
                on_done.call(());
                crate::actions::network::start_refresh(session);
            }
            Err(err) => error.set(Some(err.to_string())),
        }
    };

    rsx! {
        label { "Label"
            input {
                r#type: "text",
                placeholder: pick.as_ref().map(|pick| pick.default_label(SeedKind::Signer)).unwrap_or_else(|| "Cold signer".into()),
                value: "{label}",
                oninput: move |evt| label.set(evt.value()),
            }
        }
        label { "Authority key"
            select {
                onchange: move |evt| {
                    source.set(match evt.value().as_str() {
                        "new" => AuthoritySource::NewKey,
                        "elsewhere" => AuthoritySource::Elsewhere,
                        "account" => AuthoritySource::Account,
                        _ => AuthoritySource::Wallet,
                    });
                    error.set(None);
                },
                if creating {
                    option { value: "new", selected: source() == AuthoritySource::NewKey,
                        "A new key made here"
                    }
                }
                option { value: "wallet", selected: source() == AuthoritySource::Wallet,
                    "A hot or offline wallet of this device"
                }
                if !creating {
                    option { value: "elsewhere", selected: source() == AuthoritySource::Elsewhere,
                        "A key kept on another device, by address"
                    }
                }
                if accounts_here {
                    option { value: "account", selected: source() == AuthoritySource::Account,
                        "An account of this vault"
                    }
                }
            }
        }
        if source() == AuthoritySource::Account {
            AccountSource { seed, sub }
            if let Some(pick) = pick.as_ref() {
                if signer_here {
                    p { class: "note",
                        "This number already has its signer. Choose another number, or New sub-account."
                    }
                } else if pick.adds_key(SeedKind::Signer) {
                    p { class: "muted",
                        "Its key is added too, as the hot wallet {pick.default_label(SeedKind::Key)}. It is the signer's authority."
                    }
                } else {
                    p { class: "muted",
                        "The number's key, already here, is the signer's authority."
                    }
                }
                if pick.open.is_none() {
                    p { class: "hint",
                        "The sub-account's key is made when you add the signer, and its address shown then."
                    }
                }
            }
        }
        if source() == AuthoritySource::NewKey {
            p { class: "muted",
                "A new key is made on this device and kept in the vault as a hot wallet. It is the signer's authority."
            }
        }
        if source() == AuthoritySource::Wallet {
                WalletPicker {
                    label: "Wallet",
                    options: key_wallets.clone(),
                    selected: existing(),
                    none_label: "Choose a wallet",
                    on_change: move |id| existing.set(id),
                }
            }
        if source() == AuthoritySource::Elsewhere {
            label { "Authority address"
                input {
                    r#type: "text",
                    class: "mono",
                    placeholder: "Base58 address of the key",
                    value: "{pasted}",
                    oninput: move |evt| pasted.set(evt.value()),
                }
            }
        }
        WalletPicker {
            label: "Pays fees (optional)",
            options: payer_wallets.clone(),
            selected: fee_payer(),
            none_label: match source() {
                AuthoritySource::NewKey => "The new key",
                AuthoritySource::Account => "The number's key",
                AuthoritySource::Wallet | AuthoritySource::Elsewhere => "The authority key, if it is on this device",
            },
            on_change: move |id| fee_payer.set(id),
        }
        if let Some(address) = address_preview {
            p { class: "wallet-fact",
                span { class: "muted", "Signer address" }
                span { class: "addr-full",
                    code { class: "mono", "{address}" }
                    CopyButton { text: address.to_string() }
                }
            }
        }
        if let Some(err) = error() {
            p { class: "error", "{err}" }
        }
        div { class: "btn-row",
            button { class: "ghost", disabled: busy(), onclick: move |_| on_done.call(()), "Cancel" }
            button { class: "primary", onclick: save, disabled: busy() || signer_here,
                if busy() {
                    "Adding…"
                } else if creating {
                    "Create programmatic signer"
                } else {
                    "Add programmatic signer"
                }
            }
        }
    }
}
