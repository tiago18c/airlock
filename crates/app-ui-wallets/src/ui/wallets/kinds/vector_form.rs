//! Add-wallet form: a Vector account.

use super::*;
use crate::ui::wallets::seeds::XmssQuestionModal;
use wallet_core::vector::{
    new_key_phrase, normalize_key_phrase, parse_public_key, phrase_key, scheme_offered, signs_here,
    wallet_address, SchemeId, PROGRAM_ID,
};
use wallet_core::{format_sol, Authority, SeedId, SeedKind};
use zeroize::Zeroize;

#[derive(Clone, Copy, PartialEq, Eq)]
enum AuthoritySource {
    /// A new key made from a new recovery phrase, kept in this wallet's
    /// record.
    NewKey,
    /// A hot or offline Ed25519 wallet of this device.
    Wallet,
    /// A key kept elsewhere: paste its public key.
    Elsewhere,
    /// A wallet made before, typed in again from its recovery phrase.
    Phrase,
    /// The key of an account of this vault, at one of its numbers. Nothing
    /// is typed: the session makes it from the account.
    Account,
}

/// The key the account is made with, from a phrase: key number 0. Making a
/// post-quantum key takes a moment, so a form asks once per phrase and
/// scheme.
fn first_key(words: &str, scheme: SchemeId) -> Option<Vec<u8>> {
    let words = zeroize::Zeroizing::new(normalize_key_phrase(words).ok()?);
    phrase_key(&words, scheme, 0).ok().map(|(key, _)| key)
}

/// An account's XMSS wallet another copy of whose words may hold, asked
/// about before it is added ([`XmssQuestionModal`]).
#[derive(Clone, Debug, PartialEq)]
struct FormXmss {
    seed: SeedId,
    sub: u32,
    /// Its label.
    name: String,
    payer: Option<WalletId>,
    /// What the chain was read before asking, and what it showed.
    check: crate::actions::wallets::XmssCheck,
}

impl FormXmss {
    fn seen(&self) -> wallet_core::vector::XmssSeen {
        match self.check.arrival {
            wallet_core::vector::XmssArrival::Ask(seen) => seen,
            _ => wallet_core::vector::XmssSeen::Unread,
        }
    }
}

/// Once a wallet of an account is added from the form (`added`, its Key
/// first, with a note to show), give it its fee payer, act as it and close;
/// or say why not. With a note the form stays open on it (`added_note`)
/// until the person closes it.
fn added_from_account(
    session: Session,
    on_done: EventHandler<()>,
    mut error: Signal<Option<String>>,
    mut added_note: Signal<Option<String>>,
    payer: Option<WalletId>,
    added: Result<(Vec<WalletId>, Option<String>), String>,
) {
    match added {
        Ok((ids, note)) => {
            // The Vector wallet is added last, after its Key.
            if let Some(id) = ids.last().copied() {
                if payer.is_some() {
                    let _ = session.update_wallet(id, |kind| kind.set_fee_payer(payer));
                }
                let _ = session.select_wallet(id);
            }
            crate::actions::network::start_refresh(session);
            match note {
                Some(note) => added_note.set(Some(note)),
                None => on_done.call(()),
            }
        }
        Err(err) => error.set(Some(err)),
    }
}

/// Add a Vector wallet. Every offered scheme is listed; one this build cannot
/// keep a key of is offered only with its key elsewhere. Nothing goes on
/// chain here: Initialize is in the wallet's Settings, where its row sends.
#[component]
pub fn VectorForm(creating: bool, on_done: EventHandler<()>) -> Element {
    let session = use_context::<Session>();
    let wallets = (session.wallets)().summaries.clone();
    let payer_wallets = payers(
        &wallets,
        crate::state::use_network().is_none(),
        &session.cluster(),
    );
    let key_wallets = keys(&wallets);
    let mut label = use_signal(String::new);
    let mut scheme = use_signal(|| SchemeId::Ed25519);
    let mut source = use_signal(|| {
        if creating {
            AuthoritySource::NewKey
        } else {
            AuthoritySource::Wallet
        }
    });
    let mut existing = use_signal(|| None::<WalletId>);
    let mut pasted = use_signal(String::new);
    // A new key made from a phrase: the words, shown once to write down.
    let mut made_phrase = use_signal(new_key_phrase);
    let mut written = use_signal(|| false);
    let mut typed_phrase = use_signal(String::new);
    // The words are wiped when the form goes, and read in place rather than
    // copied into a memo that would keep them.
    use_drop(move || {
        made_phrase.write().zeroize();
        typed_phrase.write().zeroize();
    });
    let phrase_key_preview = use_memo(move || match source() {
        AuthoritySource::NewKey => first_key(&made_phrase.read(), scheme()),
        AuthoritySource::Phrase => first_key(&typed_phrase.read(), scheme()),
        AuthoritySource::Wallet | AuthoritySource::Elsewhere | AuthoritySource::Account => None,
    });
    let mut fee_payer = use_signal(|| None::<WalletId>);
    let mut error = use_signal(|| None::<String>);
    let mut rent = use_signal(|| None::<wallet_flows::vector::InitializeCost>);
    let network = crate::state::use_network();
    let seed = use_signal(|| None::<SeedId>);
    let sub = use_signal(|| 0u32);
    let mut busy = use_signal(|| false);
    // An account's XMSS wallet asked about before it is added.
    let mut question = use_signal(|| None::<FormXmss>);
    // Added, with something to say first: what the chain showed changed, or
    // the account's state could not be taken.
    let added_note = use_signal(|| None::<String>);
    // An account makes a key of every scheme, and offers those this build
    // keeps the key of.
    let from_account = signs_here;
    let accounts_here = !session.seeds_here().is_empty();
    let pick = (source() == AuthoritySource::Account)
        .then(|| account_pick(session, seed(), sub()))
        .flatten();
    let kind = SeedKind::Vector { scheme: scheme() };
    // What the number has of the scheme chosen, as a reason not to add it.
    let unavailable = pick.as_ref().and_then(|pick| {
        if pick.has(kind) {
            Some("This number already has this wallet. Choose another scheme or number.")
        } else if pick.closed(kind) {
            Some("This wallet was closed at this number, and its key is not used again. Choose New sub-account for a new one.")
        } else {
            None
        }
    });

    // Rent for the chosen scheme, when a node can say.
    use_effect(move || {
        let chosen = scheme();
        rent.set(None);
        let Some(network) = network else {
            return;
        };
        spawn(async move {
            let Ok(rpc) = network.rpc() else {
                return;
            };
            if let Ok(cost) = wallet_flows::vector::initialize_cost(rpc.as_ref(), chosen).await {
                if *scheme.peek() == chosen {
                    rent.set(Some(cost));
                }
            }
        });
    });

    let key_preview = match source() {
        AuthoritySource::Wallet => existing()
            .filter(|_| scheme() == SchemeId::Ed25519)
            .and_then(|id| key_wallets.iter().find(|wallet| wallet.id == id))
            .and_then(|wallet| wallet.address)
            .map(|pubkey| pubkey.to_bytes().to_vec()),
        AuthoritySource::Elsewhere => parse_public_key(scheme(), &pasted()).ok(),
        AuthoritySource::NewKey | AuthoritySource::Phrase => phrase_key_preview(),
        // The keys added at the number: none is made here. A key not added
        // yet is added with its wallet, and shown then.
        AuthoritySource::Account => {
            pick.as_ref()
                .and_then(|pick| pick.open.as_ref())
                .and_then(|open| match scheme() {
                    SchemeId::Ed25519 => Some(open.ed25519.to_bytes().to_vec()),
                    other => open.key(other).map(<[u8]>::to_vec),
                })
        }
    };
    // An ML-DSA-44 address takes a moment (its key is prepared first), so it
    // is made once per key rather than on every keystroke elsewhere.
    let chosen_scheme = scheme();
    let key_known = key_preview.is_some();
    let address_preview = use_memo(use_reactive!(|(chosen_scheme, key_preview)| {
        key_preview
            .as_ref()
            .and_then(|key| wallet_address(&PROGRAM_ID, chosen_scheme, key).ok())
    }));

    let paste_placeholder = match scheme() {
        SchemeId::Ed25519 => "Base58 Ed25519 address",
        SchemeId::MlDsa44 => "ML-DSA-44 public key (hex)",
        SchemeId::Falcon512 => "Falcon-512 public key (hex)",
        SchemeId::Xmss => "XMSS public key (hex)",
        SchemeId::Mayo2 => "MAYO-2 public key (hex)",
    };

    let save = move |_| {
        error.set(None);
        if busy() {
            return;
        }
        let chosen = scheme();
        if source() == AuthoritySource::Account {
            let Some(pick) = account_pick(session, seed(), sub()) else {
                error.set(Some("Choose an account.".into()));
                return;
            };
            let kind = SeedKind::Vector { scheme: chosen };
            if !scheme_offered(chosen) || !from_account(chosen) {
                error.set(Some(format!(
                    "An account makes no {} wallet here.",
                    chosen.label()
                )));
                return;
            }
            if pick.has(kind) || pick.closed(kind) {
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
                use wallet_core::vector::XmssArrival;
                let added = if chosen == SchemeId::Xmss {
                    // Checked first: asked about when a copy of the words
                    // may hold the wallet and the chain shows no use.
                    match crate::actions::wallets::check_xmss(session, pick.seed, pick.sub).await {
                        Err(err) => Err(err),
                        Ok(check) if matches!(check.arrival, XmssArrival::Ask(_)) => {
                            busy.set(false);
                            question.set(Some(FormXmss {
                                seed: pick.seed,
                                sub: pick.sub,
                                name,
                                payer,
                                check,
                            }));
                            return;
                        }
                        Ok(check) => crate::actions::wallets::open_xmss(
                            session, pick.seed, pick.sub, &name, check, None,
                        )
                        .await
                        .map(|opened| (opened.added, opened.note)),
                    }
                } else {
                    session
                        .open_kind(pick.seed, pick.sub, kind, &name)
                        .await
                        .map(|ids| (ids, None))
                        .map_err(|err| err.to_string())
                };
                busy.set(false);
                added_from_account(session, on_done, error, added_note, payer, added);
            });
            return;
        }
        let name = label().trim().to_string();
        if name.is_empty() {
            error.set(Some("Label is required.".into()));
            return;
        }
        if !scheme_offered(chosen) {
            error.set(Some(format!("{} wallets are not offered.", chosen.label())));
            return;
        }
        if matches!(source(), AuthoritySource::NewKey | AuthoritySource::Phrase)
            && !signs_here(chosen)
        {
            error.set(Some(format!(
                "This build cannot keep a {} key. Add it with its key on another device.",
                chosen.label()
            )));
            return;
        }
        // A key made from a phrase: new, once its words are written down, or
        // typed in again.
        let made = match source() {
            AuthoritySource::NewKey => {
                if !written() {
                    error.set(Some(
                        "Write the recovery phrase down first, then tick that you did.".into(),
                    ));
                    return;
                }
                Some(WalletRecord::vector_from_phrase(
                    name.clone(),
                    chosen,
                    PROGRAM_ID,
                    &made_phrase(),
                    false,
                ))
            }
            AuthoritySource::Phrase => Some(WalletRecord::vector_from_phrase(
                name.clone(),
                chosen,
                PROGRAM_ID,
                &typed_phrase(),
                true,
            )),
            AuthoritySource::Wallet | AuthoritySource::Elsewhere | AuthoritySource::Account => None,
        };
        if let Some(made) = made {
            let mut wallet = match made {
                Ok(wallet) => wallet,
                Err(err) => {
                    error.set(Some(err.to_string()));
                    return;
                }
            };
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
            return;
        }
        let (key, authority) = match source() {
            AuthoritySource::Wallet => {
                let known = keys(&(session.wallets)().summaries.clone());
                let found = existing()
                    .filter(|_| chosen == SchemeId::Ed25519)
                    .and_then(|id| {
                        known
                            .iter()
                            .find(|wallet| wallet.id == id)
                            .and_then(|wallet| wallet.address.map(|address| (address, id)))
                    });
                match found {
                    Some((pubkey, id)) => {
                        (pubkey.to_bytes().to_vec(), Authority::Wallet { wallet: id })
                    }
                    None => {
                        error.set(Some(
                            "Pick the wallet whose key signs for this account.".into(),
                        ));
                        return;
                    }
                }
            }
            AuthoritySource::NewKey | AuthoritySource::Phrase | AuthoritySource::Account => return,
            AuthoritySource::Elsewhere => match parse_public_key(chosen, &pasted()) {
                Ok(key) => {
                    // An Ed25519 key that is a wallet here signs as that wallet.
                    let authority = keys(&(session.wallets)().summaries.clone())
                        .iter()
                        .find(|wallet| {
                            chosen == SchemeId::Ed25519
                                && wallet.address.map(|address| address.to_bytes().to_vec())
                                    == Some(key.clone())
                        })
                        .map(|wallet| Authority::Wallet { wallet: wallet.id })
                        .unwrap_or(Authority::Outside);
                    (key, authority)
                }
                Err(err) => {
                    error.set(Some(err.to_string()));
                    return;
                }
            },
        };
        let mut wallet = WalletRecord::vector(name, chosen, PROGRAM_ID, key, authority);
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
                placeholder: pick.as_ref().map(|pick| pick.default_label(kind)).unwrap_or_else(|| "Quantum".into()),
                value: "{label}",
                oninput: move |evt| label.set(evt.value()),
            }
        }
        label { "Scheme"
            select {
                onchange: move |evt| {
                    if let Some(next) = SchemeId::ALL.iter().copied().find(|scheme| scheme.label() == evt.value()) {
                        scheme.set(next);
                        error.set(None);
                        if source() == AuthoritySource::Account && from_account(next) {
                            // The account stays the source.
                        } else if creating && signs_here(next) {
                            source.set(AuthoritySource::NewKey);
                        } else if next == SchemeId::Ed25519 {
                            source.set(AuthoritySource::Wallet);
                        } else {
                            source.set(AuthoritySource::Elsewhere);
                        }
                    }
                },
                for option in SchemeId::ALL.into_iter().filter(|option| scheme_offered(*option)).filter(|option| source() != AuthoritySource::Account || from_account(*option)) {
                    option {
                        value: "{option.label()}",
                        selected: scheme() == option,
                        disabled: pick.as_ref().is_some_and(|pick| {
                            let kind = SeedKind::Vector { scheme: option };
                            pick.has(kind) || pick.closed(kind)
                        }),
                        if pick.as_ref().is_some_and(|pick| pick.has(SeedKind::Vector { scheme: option })) {
                            "{option.label()} — added at this number"
                        } else if pick.as_ref().is_some_and(|pick| pick.closed(SeedKind::Vector { scheme: option })) {
                            "{option.label()} — closed at this number"
                        } else if option == SchemeId::Falcon512 {
                            "Falcon-512 (experimental)"
                        } else if option == SchemeId::Mayo2 {
                            "MAYO-2 (experimental)"
                        } else if option == SchemeId::Xmss {
                            "XMSS (one device only)"
                        } else if signs_here(option) {
                            "{option.label()}"
                        } else {
                            "{option.label()} — key on another device only"
                        }
                    }
                }
            }
        }
        // The whole account's rent. Initialize pays only what the address
        // lacks of it: less when someone sent SOL there first, or began to
        // create the account. The address is not known before the key is.
        if let Some(cost) = rent() {
            p { class: "wallet-fact",
                span { class: "muted", "Rent to initialize" }
                span { "at most {format_sol(cost.rent)}" }
            }
            if cost.transactions > 1 {
                p { class: "note",
                    "Its account is created by {cost.transactions} transactions, one after another (more, should two of its steps no longer fit in one), each paid by the fee payer. The rent stays in the account, and comes back when the wallet is closed."
                }
            }
        }
        label { "Authority key"
            select {
                onchange: move |evt| {
                    source.set(match evt.value().as_str() {
                        "new" => AuthoritySource::NewKey,
                        "elsewhere" => AuthoritySource::Elsewhere,
                        "phrase" => AuthoritySource::Phrase,
                        "account" => AuthoritySource::Account,
                        _ => AuthoritySource::Wallet,
                    });
                    error.set(None);
                },
                if signs_here(scheme()) {
                    option {
                        value: "new",
                        selected: source() == AuthoritySource::NewKey,
                        "A new key made here from a new recovery phrase"
                    }
                }
                if signs_here(scheme()) {
                    option {
                        value: "phrase",
                        selected: source() == AuthoritySource::Phrase,
                        "A recovery phrase written down before"
                    }
                }
                option {
                    value: "wallet",
                    selected: source() == AuthoritySource::Wallet,
                    disabled: scheme() != SchemeId::Ed25519,
                    "A hot or offline wallet of this device"
                }
                option {
                    value: "elsewhere",
                    selected: source() == AuthoritySource::Elsewhere,
                    "A key kept on another device"
                }
                if accounts_here && from_account(scheme()) {
                    option {
                        value: "account",
                        selected: source() == AuthoritySource::Account,
                        "An account of this vault"
                    }
                }
            }
        }
        if source() == AuthoritySource::Account {
            AccountSource { seed, sub }
            if let Some(pick) = pick.as_ref() {
                if let Some(why) = unavailable {
                    p { class: "note", "{why}" }
                } else {
                    if pick.adds_key(kind) {
                        p { class: "muted",
                            "Its key is added too, as the hot wallet {pick.default_label(SeedKind::Key)}. It signs for this account."
                        }
                    }
                    if scheme() == SchemeId::Xmss {
                        p { class: "note",
                            "An XMSS key signs from one device only, and this account's words may be on another device: typed in there, or made there. "
                            if network.is_some() {
                                "Adding it reads the chain first: a key in use there, or an account another device set up, comes in restored, and otherwise you are asked whether another device or copy holds it or ever signed. Restored, it signs nothing until it has moved to its next key: press Rotate key in its Settings once it is added. An account not on this cluster yet is initialized first."
                            } else {
                                "This device has no node to check the chain, so you are asked whether another device or copy holds it or ever signed. Restored, it signs nothing until it has moved to its next key: scan the account's state from the online device on Review and Sign, then press Rotate key."
                            }
                        }
                    }
                    if !key_known {
                        p { class: "hint",
                            "Its {scheme().label()} key is not added to this number yet: it is added with the wallet, and the wallet's address shown then. Making it takes a moment."
                        }
                    }
                }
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
        if source() == AuthoritySource::Elsewhere && scheme().key_len() > 33 {
            p { class: "hint",
                "A long key is easier to bring over with Export public key on the other device, then Add wallet, From another device here."
            }
        }
        if source() == AuthoritySource::Elsewhere {
            label { "Public key"
                input {
                    r#type: "text",
                    class: "mono",
                    placeholder: "{paste_placeholder}",
                    value: "{pasted}",
                    oninput: move |evt| pasted.set(evt.value()),
                }
            }
        }
        if source() == AuthoritySource::NewKey {
            p { class: "note",
                if scheme().is_stateful() {
                    "Every key this account will hold is made from these 24 words, so they bring it back if this device is lost. Write them down, in order, and keep them offline. Anyone with them controls the account."
                } else {
                    "This account's key is made from these 24 words, so they bring it back if this device is lost. Write them down, in order, and keep them offline. Anyone with them controls the account."
                }
            }
            ol { class: "seed-words",
                for (i, word) in made_phrase().split_whitespace().map(str::to_string).enumerate() {
                    li { key: "{i}",
                        span { class: "muted", "{i + 1}" }
                        span { class: "mono", "{word}" }
                    }
                }
            }
            label { class: "check",
                input {
                    r#type: "checkbox",
                    checked: written(),
                    onchange: move |evt| written.set(evt.checked()),
                }
                "I wrote the words down"
            }
        }
        if source() == AuthoritySource::Phrase {
            label { "Recovery phrase"
                textarea {
                    class: "mono",
                    placeholder: "The words, in order",
                    autocomplete: "off",
                    autocapitalize: "off",
                    autocorrect: "off",
                    spellcheck: "false",
                    value: "{typed_phrase}",
                    oninput: move |evt| typed_phrase.set(evt.value()),
                }
            }
            p { class: "note",
                if !scheme().is_stateful() {
                    "The words make the key the account was made with. The wallet address below is the account's when the words and the scheme are the ones it was made with."
                } else if network.is_some() {
                    "The wallet starts at the key the account was made with, and signs nothing but a move to the next key: Rotate key in its Settings reads the account's state from the node, finds the key the account holds now among the phrase's keys, and signs that move at the last leaf of that key, since a lost copy may have used the others."
                } else {
                    "The wallet starts at the key the account was made with. Before it signs anything, scan the account's state from the online device: this device finds the key the account holds now among the phrase's keys. It then signs nothing but a move to the next key, at the last leaf of that key, since a lost copy may have used the others."
                }
            }
        }
        WalletPicker {
            label: "Pays fees",
            options: payer_wallets.clone(),
            selected: fee_payer(),
            none_label: "Choose a hot wallet",
            on_change: move |id| fee_payer.set(id),
        }
        if let Some(address) = address_preview() {
            p { class: "wallet-fact",
                span { class: "muted", "Wallet address" }
                span { class: "addr-full",
                    code { class: "mono", "{address}" }
                    CopyButton { text: address.to_string() }
                }
            }
        }
        if let Some(err) = error() {
            p { class: "error", "{err}" }
        }
        if let Some(asked) = question() {
            XmssQuestionModal {
                name: asked.name.clone(),
                seen: asked.seen(),
                on_answer: move |answer: Option<bool>| {
                    question.set(None);
                    let Some(restored) = answer else {
                        return;
                    };
                    let asked = asked.clone();
                    busy.set(true);
                    spawn(async move {
                        let added = crate::actions::wallets::open_xmss(
                            session,
                            asked.seed,
                            asked.sub,
                            &asked.name,
                            asked.check,
                            Some(restored),
                        )
                        .await
                        .map(|opened| (opened.added, opened.note));
                        busy.set(false);
                        added_from_account(
                            session,
                            on_done,
                            error,
                            added_note,
                            asked.payer,
                            added,
                        );
                    });
                },
            }
        }
        if let Some(said) = added_note() {
            p { class: "note vector-added-note", "{said}" }
            div { class: "btn-row",
                button { class: "primary", onclick: move |_| on_done.call(()), "Close" }
            }
        } else {
        div { class: "btn-row",
            button { class: "ghost", disabled: busy(), onclick: move |_| on_done.call(()), "Cancel" }
            button { class: "primary", onclick: save,
                disabled: busy() || (source() == AuthoritySource::Account && unavailable.is_some()),
                if busy() {
                    "Adding…"
                } else if creating {
                    "Create Vector wallet"
                } else {
                    "Add Vector wallet"
                }
            }
        }
        }
    }
}
