//! What stands between the transaction and a signature: a rebuild, a stale
//! blockhash, and who still has to sign.

use super::*;
use wallet_core::{Category, WalletSort};

/// Shown when a required signer is an address no key signs for.
#[component]
pub(in crate::ui) fn RebuildBanner(plan: Result<AdaptPlan, String>, online: bool) -> Element {
    let session = use_context::<Session>();
    let busy = session.forms.sign.rebuilding;
    let plan = match plan {
        Ok(plan) => plan,
        Err(problem) => {
            return rsx! {
                div { class: "callout",
                    p { class: "error", role: "alert", "{problem}" }
                    p { class: "muted", "It cannot be signed as it stands." }
                }
            }
        }
    };
    let fee_payer = plan.fee_payer;
    rsx! {
        div { class: "callout",
            for (i, asked) in plan.asked().into_iter().enumerate() {
                match asked {
                    AskedWallet::Squads { vault, member, .. } => rsx! {
                        p { key: "{i}",
                            "No key signs as "
                            Address { pubkey: vault }
                            ". Rebuilt, this is a proposal of its multisig, made by "
                            Address { pubkey: member }
                            "."
                        }
                    },
                    AskedWallet::Programmatic { authority, address, .. } => rsx! {
                        p { key: "{i}",
                            "No key signs as "
                            Address { pubkey: address }
                            ". Rebuilt, this runs as it, authorized by "
                            Address { pubkey: authority }
                            "."
                        }
                    },
                    AskedWallet::Vector { scheme, address, .. } => rsx! {
                        p { key: "{i}",
                            "No key signs as "
                            Address { pubkey: address }
                            ". Rebuilt, this runs as it, authorized by its {scheme.label()} key."
                        }
                    },
                }
            }
            p { class: "muted",
                Address { pubkey: fee_payer }
                " pays the fee."
            }
            div { class: "btn-row",
                // Not a second brand primary beside the action bar's: Sign
                // stays disabled until the rebuild, so this is the one way
                // forward, in the amber of a step to go ahead with.
                button {
                    class: "warn solid",
                    disabled: !online || busy(),
                    onclick: move |_| rebuild_loaded(session),
                    if busy() { "Rebuilding…" } else { "Rebuild the transaction" }
                }
                if !online {
                    span { class: "hint", "Needs a connection." }
                }
            }
        }
    }
}

/// Moves an expired transaction that this device has nothing left to sign
/// to a fresh blockhash, for any transaction not on a durable nonce. Every
/// other move happens on the Sign press.
///
/// A bare button beside the bar's primary. `only_way` while the bar has no
/// primary that can be pressed: then it is the way forward, `.warn.solid`,
/// never a second brand-filled button.
#[component]
pub(in crate::ui) fn RefreshBlockhash(only_way: bool) -> Element {
    let session = use_context::<Session>();
    let busy = use_signal(|| false);
    rsx! {
        button {
            class: if only_way { "warn solid" } else { "" },
            disabled: busy(),
            title: "A transaction is only accepted for about 30 seconds after its blockhash. An authorization inside it does not cover the blockhash, so it stays.",
            onclick: move |_| refresh_loaded(session, busy),
            if busy() { "Rebuilding…" } else { "Rebuild on a fresh blockhash" }
        }
    }
}

/// For each XMSS account that keeps its key and has not signed, the leaf
/// the transaction has it sign with, and a way to build it for another: the
/// one the device that holds the key named when it refused this one. Folded
/// away, since it is needed only after such a refusal.
#[component]
pub(in crate::ui) fn BuildForLeaf(leaves: Vec<wallet_core::relay::XmssLeaf>) -> Element {
    let open = use_signal(|| false);
    rsx! {
        crate::ui::Accordion { title: "Build for another XMSS leaf", open,
            for leaf in leaves {
                LeafRow { key: "{leaf.account}", account: leaf.account, named: leaf.leaf }
            }
        }
    }
}

#[component]
fn LeafRow(account: Pubkey, named: u32) -> Element {
    let session = use_context::<Session>();
    let mut typed = use_signal(String::new);
    let busy = session.forms.sign.rebuilding;
    let asked = typed()
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|asked| *asked != named);
    // The wallet is known by its address, the account's system PDA.
    let wallet = wallet_core::vector::system_pda(&account);
    rsx! {
        p { class: "muted",
            "This transaction has "
            Address { pubkey: wallet }
            " sign with leaf {named} of its key. When the device that holds the key refuses it and names another leaf, build it for that one. Signatures made before are cleared."
        }
        div { class: "btn-row",
            label { "Leaf the key device named"
                input {
                    r#type: "number",
                    inputmode: "numeric",
                    min: "0",
                    value: "{typed}",
                    oninput: move |evt| typed.set(evt.value()),
                }
            }
            button { class: "sm",
                disabled: asked.is_none() || busy(),
                onclick: move |_| {
                    if let Some(leaf) = asked {
                        build_for_leaf(session, account, leaf);
                    }
                },
                if busy() { "Building…" } else { "Build for leaf" }
            }
        }
    }
}

/// `share` opens the share dialog, for a signature that has to come from
/// another device: such a row offers it at its end. `None` while Share is
/// the screen's primary button, so it is offered once.
#[component]
fn SignerRow(
    line: wallet_core::SignerLine,
    inspect: bool,
    #[props(default)] share: Option<Signal<bool>>,
    /// In a v2 transaction: the scheme its key signs with.
    #[props(default)]
    scheme: Option<SignerScheme>,
) -> Element {
    // A phone has no width for the chip beside the address: it goes up
    // beside the role.
    let phone = crate::ui::use_phone_layout();
    let role = match line.role {
        SignerRole::FeePayer => "Fee payer",
        SignerRole::Signer => "Signer",
        SignerRole::Authority { .. } => "Authority",
    };
    let state = rsx! {
        if let Some(scheme) = scheme {
            span { class: "chip kind", title: "{scheme.title()}", "{scheme.label}" }
        }
        SignerChip { line, scheme }
    };
    let share_button = match share.filter(|_| line.state == SignerState::Missing) {
        Some(mut open) => rsx! {
            button { class: "sm signer-share",
                r#type: "button",
                title: "Share with another device",
                onclick: move |_| open.set(true),
                "Share"
            }
        },
        None => rsx! {},
    };
    rsx! {
        li { class: if phone { "book-row signer-row stacked" } else { "book-row signer-row" },
            if phone {
                div { class: "chip-row signer-head",
                    span { class: "signer-role", "{role}" }
                    {state.clone()}
                    {share_button.clone()}
                }
            }
            div { class: "chip-row",
                if !phone {
                    span { class: "signer-role", "{role}" }
                }
                // Copy sits right after the address it copies, before the chip.
                AddressRow { pubkey: line.authority_chip(), full: inspect, no_copy: true,
                    CopyButton { text: line.authority_chip().to_string() }
                    if let SignerRole::Authority { address } = line.role {
                        // Do not print one address twice around "for".
                        if line.authority_chip() != address {
                            span { class: "muted", "for" }
                            Address { pubkey: address }
                        }
                    }
                    if !phone {
                        {state}
                    }
                }
                if !phone {
                    {share_button}
                }
            }
        }
    }
}

/// Where a signature stands, and for one not made yet, what holds its key.
#[component]
fn SignerChip(
    line: wallet_core::SignerLine,
    #[props(default)] scheme: Option<SignerScheme>,
) -> Element {
    let session = use_context::<Session>();
    match line.state {
        SignerState::Signed => {
            let signed = signed_words(scheme);
            rsx! { span { class: "chip ok", "{signed}" } }
        }
        SignerState::Invalid => rsx! { span { class: "chip danger", "invalid signature" } },
        SignerState::Local => rsx! { span { class: "chip info", "on this device · not signed" } },
        SignerState::Device => match line.on_device {
            Some(wallet_core::HardwareVendor::SeedVault) => rsx! {
                span { class: "chip kind", "in the Seed Vault · not signed" }
            },
            Some(vendor) => rsx! {
                span { class: "chip info", "on a {vendor.label()} · not signed" }
            },
            None => rsx! { span { class: "chip info", "on a hardware wallet · not signed" } },
        },
        SignerState::Missing => {
            // Where this device knows what holds the key, it says so, in the
            // words of the Wallets screen.
            let category = (session.directory)()
                .describe(&line.authority_chip())
                .category;
            let text = match category {
                Category::Wallet(WalletSort::Cold) => "needed from its offline device",
                Category::Wallet(WalletSort::Hardware) => "needed from its hardware wallet",
                _ => "needed from elsewhere",
            };
            rsx! { span { class: "chip warn", "{text}" } }
        }
    }
}

/// The scheme a signer of a v2 transaction signs with (SIMD-0759), as its
/// row's chip names it, and the bytes its signature takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) struct SignerScheme {
    pub label: &'static str,
    pub signature_len: usize,
}

impl SignerScheme {
    pub(in crate::ui) fn of(scheme: wallet_core::SignatureScheme) -> Self {
        Self {
            label: match scheme {
                wallet_core::SignatureScheme::Ed25519 => "Ed25519",
                wallet_core::SignatureScheme::MlDsa44 => "ML-DSA-44",
            },
            signature_len: scheme.signature_len(),
        }
    }

    /// What its chip says for a pointer resting on it.
    fn title(self) -> String {
        format!(
            "Signs with its {} key: a signature of {} bytes",
            self.label,
            wallet_core::group_thousands(&self.signature_len.to_string())
        )
    }
}

/// The chip of a signature that is in: "signed", and for a scheme whose
/// signature is not the 64 bytes every Ed25519 one is, how long it is.
pub(in crate::ui) fn signed_words(scheme: Option<SignerScheme>) -> String {
    match scheme {
        Some(scheme) if scheme.signature_len != 64 => format!(
            "signed · {} bytes",
            wallet_core::group_thousands(&scheme.signature_len.to_string())
        ),
        _ => "signed".to_string(),
    }
}

/// The scheme of each signer of `tx`, by its address: empty unless it is a
/// v2 transaction, where every signer is Ed25519 and none is said.
pub(in crate::ui) fn signer_schemes(tx: &wallet_core::DecodedTx) -> Vec<(Pubkey, SignerScheme)> {
    if tx.format != wallet_core::TxFormat::V2 {
        return Vec::new();
    }
    tx.signers
        .iter()
        .map(|slot| slot.pubkey)
        .zip(tx.signer_schemes().into_iter().map(SignerScheme::of))
        .collect()
}

/// `share` opens the share dialog; a row whose signature has to come from
/// another device offers it. `None` where the transaction cannot be shared.
/// `schemes` names the scheme of each signer of a v2 transaction
/// ([`signer_schemes`]).
#[component]
pub(in crate::ui) fn SignerList(
    status: SigningStatus,
    inspect: bool,
    #[props(default)] share: Option<Signal<bool>>,
    #[props(default)] schemes: Vec<(Pubkey, SignerScheme)>,
) -> Element {
    let scheme_of = |line: &wallet_core::SignerLine| match line.key {
        wallet_core::SignerKey::Key(key) => schemes
            .iter()
            .find(|(signer, _)| *signer == key)
            .map(|(_, scheme)| *scheme),
        wallet_core::SignerKey::Authority(_) => None,
    };
    let authorities: Vec<_> = status
        .lines
        .iter()
        .cloned()
        .enumerate()
        .filter(|(_, line)| matches!(line.role, SignerRole::Authority { .. }))
        .collect();
    let outer: Vec<_> = status
        .lines
        .iter()
        .cloned()
        .enumerate()
        .filter(|(_, line)| !matches!(line.role, SignerRole::Authority { .. }))
        .collect();
    rsx! {
        if !authorities.is_empty() {
            h4 { "Authorization (intent)" }
            ul { class: "book-list",
                for (i, line) in authorities {
                    SignerRow { key: "{i}", line, inspect, share }
                }
            }
            h4 { "Transaction" }
        }
        ul { class: "book-list",
            for (i, line) in outer {
                SignerRow { key: "{i}", scheme: scheme_of(&line), line, inspect, share }
            }
        }
    }
}

/// The rotations signed on this device that it has not been shown landed,
/// each to show again for the online device. Showing one signs nothing, so
/// a code that was lost on the way, or a transaction that did not land, costs
/// no leaf.
#[component]
pub(in crate::ui) fn KeptRotations() -> Element {
    let session = use_context::<Session>();
    let mut shown = use_signal(|| None::<QrObject>);
    let wallets = (session.wallets)();
    if wallets.kept_rotations.is_empty() {
        return rsx! {};
    }
    rsx! {
        div { class: "callout",
            p {
                "Signed here, and not shown to have landed yet. Show one again for the online device to send, as often as needed: that signs nothing. Scan the account's state from the online device once it has landed."
            }
            for rotation in wallets.kept_rotations.iter().cloned() {
                {
                    let account = Pubkey::new_from_array(rotation.account);
                    let signed = rotation.signed.len();
                    rsx! {
                        div { key: "{account}", class: "btn-row",
                            span {
                                "Key rotation of "
                                Address { pubkey: account }
                                if signed > 1 {
                                    span { class: "muted", " · signed at {signed} nonces" }
                                }
                            }
                            button { class: "sm",
                                onclick: move |_| shown.set(Some(QrObject::KeyRotation(rotation.clone()))),
                                "Show again"
                            }
                        }
                    }
                }
            }
        }
        if let Some(object) = shown() {
            div { class: "modal-backdrop", onclick: move |_| shown.set(None),
                div { class: "modal", onclick: move |evt| evt.stop_propagation(),
                    div { class: "stack",
                        h3 { "Key rotation" }
                        p { class: "lede",
                            "On the online device, scan this on Review and Sign or paste the text there. It sends the move to the new key, paid by the wallet's fee payer. It carries the new public key and signatures, never a secret."
                        }
                        PayloadShare { objects: vec![object],
                            button { class: "ghost",
                                onclick: move |_| shown.set(None),
                                "Close"
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{signed_words, SignerScheme};
    use wallet_core::SignatureScheme;

    /// A v2 transaction's rows name the scheme of each signer, and one
    /// that is in says how long an ML-DSA-44 signature is. An Ed25519
    /// signature, and any signature of another transaction, says "signed".
    #[test]
    fn a_signature_that_is_in_says_how_long_an_ml_dsa_44_one_is() {
        let ml_dsa = SignerScheme::of(SignatureScheme::MlDsa44);
        let ed25519 = SignerScheme::of(SignatureScheme::Ed25519);
        assert_eq!((ml_dsa.label, ed25519.label), ("ML-DSA-44", "Ed25519"));
        assert_eq!(signed_words(Some(ml_dsa)), "signed · 2,420 bytes");
        assert_eq!(signed_words(Some(ed25519)), "signed");
        assert_eq!(signed_words(None), "signed");
        assert_eq!(
            ml_dsa.title(),
            "Signs with its ML-DSA-44 key: a signature of 2,420 bytes"
        );
    }
}
