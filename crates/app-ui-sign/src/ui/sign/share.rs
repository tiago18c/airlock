//! The transaction, its signatures and its context note, as QR codes and text,
//! apart or all in one transfer.

use super::*;

/// This device's context note for `tx`, with what a node said is stored behind
/// what it says yes to.
fn note_for(session: Session, tx: &DecodedTx) -> Result<wallet_core::protocol::TxContext, String> {
    let form = session.forms.sign;
    let known = form.vector.peek().clone();
    let stored = form.stored_behind.read().clone().unwrap_or_default();
    context_note_for(&session.reading_idls(), tx, &known)
        .map(|note| wallet_core::carrying_stored(note, &stored))
        .map_err(|err| err.to_string())
}

/// What another device needs: the transaction, the signatures made here, a
/// note saying which IDLs this device read it with, or all of them at once.
/// `complete`: every signature is in, and the other device is to submit it.
/// `status` names who has signed, for the line under each code.
#[component]
pub(in crate::ui) fn Share(
    tx: std::rc::Rc<DecodedTx>,
    complete: bool,
    status: SigningStatus,
) -> Element {
    let session = use_context::<Session>();
    let name = |pubkey: &Pubkey| crate::ui::address::name_or_short(&session, pubkey);
    let tx_caption = carries_status(&status, name);
    let form = session.forms.sign;
    let mut tab = form.share;
    let known = (form.vector)();
    let ctx = wallet_core::relay::AuthContext { vector: &known };
    let mut signatures = signature_objects(tx.as_ref());
    let own = signatures.len();
    signatures.extend(authority_signature_objects(tx.as_ref()));
    signatures.extend(vector_signature_objects(tx.as_ref(), &ctx));
    let count = signatures.len();
    let all_signed: Vec<QrObject> = signatures
        .iter()
        .map(|item| QrObject::Signature(item.signed.clone()))
        .collect();
    // A Vector signature's address is its account; every other one's is the
    // key that made it.
    let mut here = session.local_signer_pubkeys();
    here.extend(session.local_vector_accounts());
    // A hardware wallet of this vault signs on this side of the transfer.
    here.extend(session.local_device_keys().into_iter().map(|(key, _)| key));
    let signatures: Vec<ShownSignature> = signatures
        .into_iter()
        .enumerate()
        .map(|(i, item)| ShownSignature {
            local: here.contains(&item.pubkey),
            name: name(&item.pubkey),
            pubkey: item.pubkey,
            signed: item.signed,
            authorization: i >= own,
        })
        .collect();
    let shown = tx.clone();

    rsx! {
        div { class: "segmented", role: "group", aria_label: "What to share",
            button {
                class: if tab() == ShareTab::Everything { "tab on" } else { "tab" },
                onclick: move |_| tab.set(ShareTab::Everything),
                "Everything"
            }
            button {
                class: if tab() == ShareTab::Transaction { "tab on" } else { "tab" },
                onclick: move |_| tab.set(ShareTab::Transaction),
                "Transaction"
            }
            button {
                class: if tab() == ShareTab::Signatures { "tab on" } else { "tab" },
                onclick: move |_| tab.set(ShareTab::Signatures),
                "Signatures ({count})"
            }
            button {
                class: if tab() == ShareTab::Context { "tab on" } else { "tab" },
                onclick: move |_| tab.set(ShareTab::Context),
                "Context note"
            }
        }
        match tab() {
            ShareTab::Everything => rsx! {
                EverythingShare {
                    tx: shown.clone(),
                    signatures: all_signed.clone(),
                    caption: tx_caption.clone(),
                }
                NextOnOtherDevice { complete }
            },
            ShareTab::Transaction => rsx! {
                TransactionShare { tx: shown.clone(), caption: tx_caption.clone() }
                NextOnOtherDevice { complete }
            },
            ShareTab::Signatures => rsx! {
                SignaturesShare { signatures }
            },
            ShareTab::Context => rsx! {
                ContextShare { tx: shown.clone() }
            },
        }
    }
}

/// What to do with the transaction once it is shown: where the other device
/// takes it, and how what it adds comes back.
#[component]
fn NextOnOtherDevice(complete: bool) -> Element {
    rsx! {
        p { class: "share-next",
            "Next: the other device scans this on its Review and Sign screen. "
            if complete {
                "It can submit the transaction from there."
            } else {
                "Its signature comes back here through "
                strong { "Add a signature" }
                "."
            }
        }
    }
}

/// One signature of the transaction, as the Signatures tab lists it.
#[derive(Clone, PartialEq)]
struct ShownSignature {
    pubkey: Pubkey,
    signed: Signed,
    authorization: bool,
    /// Made by a key, or for a Vector account, this device holds, or by a
    /// hardware wallet of this vault.
    local: bool,
    /// What to call its address in a sentence.
    name: String,
}

/// "Carries 2 signatures: Main and Cold vault.", for a code of signatures
/// made by `names`.
fn carries_signatures(names: &[String]) -> String {
    match names {
        [] => "Carries no signatures.".into(),
        [one] => format!("Carries 1 signature: {one}."),
        many => format!("Carries {} signatures: {}.", many.len(), and_list(many)),
    }
}

/// What a code of the transaction carries of its signatures, in words, from
/// the signing status: "Carries 1 of 2 signatures: Main has signed, Cold
/// vault has not."
fn carries_status(status: &SigningStatus, name: impl Fn(&Pubkey) -> String) -> String {
    let (signed, missing): (Vec<_>, Vec<_>) = status
        .lines
        .iter()
        .partition(|line| line.state == SignerState::Signed);
    let names = |lines: Vec<&wallet_core::SignerLine>| -> Vec<String> {
        lines
            .into_iter()
            .map(|line| name(&line.authority_chip()))
            .collect()
    };
    let signed = names(signed);
    let missing = names(missing);
    let has = |names: &[String]| if names.len() == 1 { "has" } else { "have" };
    let total = status.total();
    match (signed.len(), missing.len()) {
        (0, 0) => "Carries the transaction. It needs no signatures.".into(),
        (0, 1) => format!(
            "Carries no signature yet: {} has not signed.",
            and_list(&missing)
        ),
        (0, _) => format!(
            "Carries none of its {total} signatures yet: {} have not signed.",
            and_list(&missing)
        ),
        (1, 0) => format!("Carries its 1 signature: {} has signed.", and_list(&signed)),
        (_, 0) => format!(
            "Carries all {total} signatures: {} have signed.",
            and_list(&signed)
        ),
        (count, _) => format!(
            "Carries {count} of {total} signatures: {} {} signed, {} {} not.",
            and_list(&signed),
            has(&signed),
            and_list(&missing),
            has(&missing),
        ),
    }
}

/// Which signatures the Signatures tab shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SignaturesTab {
    /// The ones this device made, in one transfer.
    Local,
    /// Every one, in one transfer.
    All,
    /// Every one, a code each.
    Individual,
}

/// The transaction's signatures: those made here, all of them, or each apart.
#[component]
fn SignaturesShare(signatures: Vec<ShownSignature>) -> Element {
    let mut tab = use_signal(|| SignaturesTab::Local);
    let count = signatures.len();
    let local: Vec<&ShownSignature> = signatures.iter().filter(|item| item.local).collect();
    let local_count = local.len();
    let local_signed: Vec<QrObject> = local
        .iter()
        .map(|item| QrObject::Signature(item.signed.clone()))
        .collect();
    let local_names: Vec<String> = local.iter().map(|item| item.name.clone()).collect();
    let all_names: Vec<String> = signatures.iter().map(|item| item.name.clone()).collect();
    let all_signed: Vec<QrObject> = signatures
        .iter()
        .map(|item| QrObject::Signature(item.signed.clone()))
        .collect();

    if signatures.is_empty() {
        return rsx! {
            p { class: "hint",
                "Nothing is signed yet. Each signature made here gets its own code, which carries the signer's address so the other device knows where it goes."
            }
        };
    }
    rsx! {
        div { class: "segmented", role: "group", aria_label: "Which signatures",
            button {
                class: if tab() == SignaturesTab::Local { "tab on" } else { "tab" },
                onclick: move |_| tab.set(SignaturesTab::Local),
                "Local ({local_count})"
            }
            button {
                class: if tab() == SignaturesTab::All { "tab on" } else { "tab" },
                onclick: move |_| tab.set(SignaturesTab::All),
                "All ({count})"
            }
            button {
                class: if tab() == SignaturesTab::Individual { "tab on" } else { "tab" },
                onclick: move |_| tab.set(SignaturesTab::Individual),
                "Individual"
            }
        }
        match tab() {
            SignaturesTab::Local => rsx! {
                if local.is_empty() {
                    p { class: "hint",
                        "None of these signatures was made by a key on this device. The All and Individual tabs share them anyway."
                    }
                } else {
                    p { class: "hint",
                        "The signatures made by keys on this device, in one transfer. Each carries its signer's address, so the device that holds the transaction knows where it goes."
                    }
                    div { class: "card",
                        div { class: "chip-row",
                            for item in local.iter() {
                                Address { key: "{item.pubkey}", pubkey: item.pubkey }
                            }
                        }
                        PayloadShare {
                            objects: local_signed.clone(),
                            short: true,
                            collapsed: true,
                            caption: carries_signatures(&local_names),
                        }
                    }
                }
            },
            SignaturesTab::All => rsx! {
                p { class: "hint",
                    "Every signature the transaction has so far, in one transfer. The device that holds the transaction adds them all at once."
                }
                div { class: "card",
                    div { class: "chip-row",
                        strong { "All {count} signatures" }
                        span { class: "chip", "one transfer" }
                    }
                    PayloadShare {
                        objects: all_signed.clone(),
                        short: true,
                        collapsed: true,
                        caption: carries_signatures(&all_names),
                    }
                }
            },
            SignaturesTab::Individual => rsx! {
                p { class: "hint",
                    "Each is one signature and its signer's address. The device that holds the transaction adds them one at a time."
                }
                for (i, item) in signatures.iter().enumerate() {
                    SignatureCard {
                        key: "{item.pubkey}-{i}",
                        pubkey: item.pubkey,
                        signed: item.signed.clone(),
                        authorization: item.authorization,
                        caption: carries_signatures(std::slice::from_ref(&item.name)),
                    }
                }
            },
        }
    }
}

/// The transaction, and in the same codes its context note unless left out.
/// The text is the transaction alone, as other tools read one.
#[component]
fn TransactionShare(tx: std::rc::Rc<DecodedTx>, caption: String) -> Element {
    let session = use_context::<Session>();
    let mut with_note = use_signal(|| true);
    let note = use_memo(use_reactive!(|(tx)| note_for(session, &tx)))();
    let mut objects = vec![QrObject::Transaction(tx.wire.clone())];
    if with_note() {
        if let Ok(context) = &note {
            objects.push(QrObject::Context(context.clone()));
        }
    }
    let tx_b64 = STANDARD.encode(&tx.wire);
    rsx! {
        p { class: "hint",
            "The whole transaction, with every signature it has so far. The other device loads it on its Review and Sign screen."
        }
        label { class: "check",
            input {
                r#type: "checkbox",
                checked: with_note(),
                disabled: note.is_err(),
                onchange: move |_| with_note.set(!with_note()),
            }
            "With its context note, in the same codes"
        }
        if let Err(err) = &note {
            p { class: "error", "{err}" }
        }
        QrCarousel { objects, caption }
        CopyableText { label: "Base64", text: tx_b64, collapsed: true }
    }
}

/// The transaction, its context note and every signature, in one transfer
/// and one JSON array. The wire already carries the signatures; they ride
/// along as objects of their own for a device that reads them apart.
#[component]
fn EverythingShare(
    tx: std::rc::Rc<DecodedTx>,
    signatures: Vec<QrObject>,
    caption: String,
) -> Element {
    let session = use_context::<Session>();
    let note = use_memo(use_reactive!(|(tx)| note_for(session, &tx)))();
    let mut objects = vec![QrObject::Transaction(tx.wire.clone())];
    if let Ok(context) = &note {
        objects.push(QrObject::Context(context.clone()));
    }
    objects.extend(signatures);
    rsx! {
        p { class: "hint",
            "The transaction, its context note and every signature it has so far, in one transfer. The other device loads it on its Review and Sign screen and takes each part in turn."
        }
        if let Err(err) = &note {
            p { class: "error", "Sent without its context note: {err}" }
        }
        PayloadShare { objects, collapsed: true, caption }
    }
}

#[component]
pub(in crate::ui) fn SignatureCard(
    pubkey: Pubkey,
    signed: Signed,
    authorization: bool,
    /// What the code carries, in words, under it.
    #[props(default)]
    caption: Option<String>,
) -> Element {
    // A typed signature goes as its whole entry, its key in it: what it
    // is said, with its size.
    let typed = match &signed {
        Signed::TypedTransaction { entry } => entry
            .first()
            .and_then(|scheme| wallet_core::SignatureScheme::try_from(*scheme).ok())
            .map(|scheme| {
                (
                    format!("{} signature", wallet_core::typed_tx::scheme_name(scheme)),
                    format!(
                        "Its whole entry, {} bytes: the key, the bump of its address and the signature. The other device derives the address from them and checks the signature before it takes it.",
                        wallet_core::group_thousands(&entry.len().to_string())
                    ),
                )
            }),
        _ => None,
    };
    let objects = vec![QrObject::Signature(signed)];
    rsx! {
        div { class: "card",
            div { class: "chip-row",
                Address { pubkey }
                if authorization {
                    span { class: "chip kind", "authorization" }
                } else if let Some((label, title)) = typed {
                    span { class: "chip", title: "{title}", "{label}" }
                } else {
                    span { class: "chip", "transaction signature" }
                }
            }
            PayloadShare { objects, short: true, collapsed: true, caption }
        }
    }
}

#[component]
pub(in crate::ui) fn ContextShare(tx: std::rc::Rc<DecodedTx>) -> Element {
    let session = use_context::<Session>();
    let form = session.forms.sign;
    let known = (form.vector)();
    let authorizations = known.len();
    let built = use_memo(use_reactive!(|(tx)| {
        note_for(session, &tx).map(|context| vec![QrObject::Context(context)])
    }))();
    let says_stored = (form.stored_behind)().is_some_and(|stored| !stored.is_empty());
    // It carries no signatures: say what it carries instead.
    let mut carried =
        vec!["the checksums of the IDLs this device read the transaction with".to_string()];
    if authorizations > 0 {
        carried.push("the nonce of each Vector account it lists".into());
    }
    if says_stored {
        carried.push("what the node says is stored behind its approval".into());
    }
    let caption = format!("Carries no signatures: {}.", and_list(&carried));
    rsx! {
        p { class: "hint",
            if authorizations > 0 {
                "Checksums of the IDLs this device read the transaction with, and the nonce of each Vector account it lists. The other device needs the note to place and sign those authorizations. A note is never signed."
            } else {
                "Checksums of the IDLs this device read the transaction with. The other device compares them with its own, after it has loaded the transaction. A note is never signed."
            }
        }
        if says_stored {
            p { class: "hint",
                "It also says what the node says is stored behind this transaction's approval, for a device that cannot ask. That device marks it as something it cannot check."
            }
        }
        p { class: "hint",
            "The Transaction tab sends the note in the same codes. Show it here on its own for a device that already has the transaction."
        }
        match built {
            Ok(objects) => rsx! {
                PayloadShare { objects, short: true, collapsed: true, caption }
            },
            Err(err) => rsx! { p { class: "error", "{err}" } },
        }
    }
}
