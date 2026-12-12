//! One number of an account: its wallets, the kinds not added yet with what
//! the chain has where each would be, and its wallets at paths of their own.

use super::*;
use wallet_core::default_label;

/// The rows of one number, as items of the list it is nested in: its kinds'
/// wallets, the line of kinds not added, its wallets at a path of their own,
/// then the signers and Vector wallets of no account its keys control.
#[component]
pub(in crate::ui) fn NumberItems(
    seed: SeedId,
    account_label: String,
    number: NumberView,
    /// This device holds the account's seed, so kinds can be added here.
    held: bool,
    current: Option<WalletId>,
) -> Element {
    let default = number.default_kind();
    rsx! {
        for (kind, wallet) in number.kinds.clone() {
            WalletEntry {
                key: "{wallet.id}",
                current: is_current(current, &wallet),
                is_default: kind == default,
                wallet,
            }
        }
        KindsLine { seed, account_label, number: number.clone(), held }
        for wallet in number.paths.clone() {
            WalletEntry { key: "{wallet.id}", current: is_current(current, &wallet), wallet }
        }
        for wallet in number.controlled.clone() {
            WalletEntry { key: "{wallet.id}", current: is_current(current, &wallet), wallet }
        }
    }
}

/// The kinds a number does not have yet, each with what the chain has where
/// it would be and, where it can be added here, a small Add.
#[component]
fn KindsLine(seed: SeedId, account_label: String, number: NumberView, held: bool) -> Element {
    let session = use_context::<Session>();
    let work = use_context::<SeedWork>();
    let network = crate::state::use_network();
    let locked = !session.is_unlocked();
    let missing: Vec<SeedKind> = kinds_offered(session.vector_offered())
        .into_iter()
        .filter(|kind| !number.has(*kind))
        .collect();
    let index = number.index;
    let open = number.sub.is_some();
    let key: NumberKey = (session.network_key(), seed, index);

    // Read once, when the number is first shown on this network. The answer
    // is kept by the screen, so a row shown again does not read again.
    let first = key.clone();
    use_effect(use_reactive!(|(first, open)| {
        if let Some(network) = network.filter(|_| open) {
            if !work.statuses.peek().contains_key(&first) {
                work.read(network, first.clone());
            }
        }
    }));

    if missing.is_empty() {
        return rsx! {};
    }
    let read = (work.statuses)().get(&key).cloned();
    let reading = (work.reading)().contains(&key);
    let adding = (work.adding)().get(&(seed, index)).copied();
    let error = (work.errors)().get(&(seed, index)).cloned();
    // Nothing that needs the vault is offered while it is locked, and an
    // account whose phrase is elsewhere adds nothing here.
    let can_add = held && !locked;

    let add = Callback::new(move |kind: SeedKind| {
        let label = default_label(&account_label, index, kind);
        let at = (seed, index);
        work.set_error(at, None);
        work.set_adding(at, Some(Some(kind)));
        let key = key.clone();
        crate::actions::spawn_app_task(async move {
            let added = session.open_kind(seed, index, kind, &label).await;
            work.set_adding(at, None);
            match added {
                Ok(_) => {
                    if let Some(network) = network {
                        work.read(network, key);
                    }
                }
                Err(err) => work.set_error(at, Some(crate::actions::sentence(err))),
            }
        });
    });

    rsx! {
        li { class: "seed-kinds",
            span { class: "seed-kinds-title", "Not added" }
            ul { class: "seed-kind-list",
                for kind in missing {
                    li { class: "seed-kind", key: "{kind.label()}",
                        span { class: "seed-kind-name", "{kind.label()}" }
                        match read.as_ref() {
                            Some(StatusRead::Read(found)) => match status_words(found, kind) {
                                Some((words, care, why)) => rsx! {
                                    span {
                                        class: if care { "chip warn" } else { "seed-kind-status" },
                                        title: why,
                                        "{words}"
                                    }
                                },
                                None => rsx! {},
                            },
                            Some(StatusRead::Failed(why)) => rsx! {
                                span { class: "seed-kind-status", title: "{why}", "not read" }
                            },
                            None if reading => rsx! {
                                span { class: "seed-kind-status", "reading…" }
                            },
                            None => rsx! {},
                        }
                        if number.closed(kind) {
                            span { class: "chip",
                                title: "Closed on chain from this device. Its key is not used again: add one at another sub-account.",
                                "closed"
                            }
                        } else if can_add {
                            button { class: "sm",
                                title: "Add the {kind.label()} wallet, made from this account's recovery phrase",
                                disabled: adding.is_some(),
                                aria_busy: adding == Some(Some(kind)),
                                onclick: move |_| add.call(kind),
                                if adding == Some(Some(kind)) { "Adding…" } else { "Add" }
                            }
                        }
                    }
                }
            }
            if adding.flatten().is_some_and(|kind| matches!(kind, SeedKind::Vector { scheme } if scheme.is_stateful())) {
                p { class: "seed-kinds-note muted", "Making its keys. This takes a few seconds." }
            }
            if let Some(error) = error {
                p { class: "error seed-kinds-note", "{error}" }
            }
        }
    }
}
