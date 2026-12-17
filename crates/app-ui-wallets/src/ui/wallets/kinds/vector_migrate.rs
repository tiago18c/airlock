//! Moving a Vector wallet's account to another key, in its Settings: pick
//! a key of this device that no Vector wallet signs with yet, and the move
//! opens on Review and Sign. The wallet keeps its name, its address and
//! what it holds; once the move lands, the Wallets list reads it and the
//! wallet is listed under the key it moved to.

use super::*;
use wallet_core::vector::{MigrationCandidate, MigrationTarget, SchemeId};
use wallet_core::SeedRecord;

/// How a key of [`Session::migration_targets`] is named in the picker: the
/// wallet that holds an Ed25519 key, or the account number a post-quantum
/// key is of.
pub(in crate::ui) fn target_name(
    candidate: &MigrationCandidate,
    wallets: &[WalletSummary],
    seeds: &[SeedRecord],
) -> String {
    match candidate.target {
        MigrationTarget::Wallet(id) => {
            let label = wallets
                .iter()
                .find(|wallet| wallet.id == id)
                .map_or("a wallet of this device", |wallet| wallet.label.as_str());
            format!("Ed25519 key of {label}")
        }
        MigrationTarget::SeedKey { seed, sub, scheme } => {
            let Some(record) = seeds.iter().find(|record| record.id == seed) else {
                return format!("{} key of an account", scheme.label());
            };
            let sub_label = record.sub(sub).and_then(|open| open.label.as_deref());
            format!(
                "{} key of {}",
                scheme.label(),
                crate::ui::wallets::seeds::number_name(&record.label, sub, sub_label)
            )
        }
    }
}

/// What names a key the picker offers, for a pointer resting on it: its
/// address for an Ed25519 key, the address it signs for itself for an
/// ML-DSA-44 key, and the SHA-256 of its public key for any other.
pub(in crate::ui) fn key_tip(scheme: SchemeId, key: &[u8]) -> String {
    format!("{}: {}", scheme.shown_key_is(), scheme.show_key(key))
}

/// What the picker's value is for a key, and back.
fn target_value(target: MigrationTarget) -> String {
    match target {
        MigrationTarget::Wallet(id) => format!("wallet:{id}"),
        MigrationTarget::SeedKey { seed, sub, scheme } => {
            format!("seed:{seed}:{sub}:{}", scheme.label())
        }
    }
}

/// What is said of a move to `scheme` before it is signed, beyond that the
/// key it has now no longer acts: how the new key comes in, and what is
/// still to send for a key that takes several transactions.
pub(in crate::ui) fn move_notes(scheme: SchemeId) -> Vec<String> {
    let mut notes = Vec::new();
    if scheme == SchemeId::Xmss {
        notes.push(
            "After the move, press Rotate key in Settings before it can sign anything else."
                .to_string(),
        );
    }
    let later = scheme.initialize_count().saturating_sub(1);
    if later > 0 {
        let transactions = later.div_ceil(scheme.initializes_per_transaction());
        notes.push(format!(
            "Then {} from Initialize in Settings before it can sign again.",
            if transactions == 1 {
                "one more transaction".to_string()
            } else {
                format!("{transactions} more transactions")
            }
        ));
    }
    notes
}

/// What is warned of before a move to `scheme`. An XMSS key signs once per
/// leaf, and a number of an account has one line of XMSS keys: another
/// device with the same words may sign with the same key from its first
/// leaf, and this device's leaf marks (`LeafMarks`) do not tell it which
/// are used. Two signatures with one leaf let others forge more.
pub(in crate::ui) fn move_warning(scheme: SchemeId) -> Option<&'static str> {
    scheme.is_stateful().then_some(
        "Do this only if the key's recovery phrase is on no other device, now or later. Two devices can sign with the same part of an XMSS key, which lets others take the funds.",
    )
}

/// Move to another key, in a Vector wallet's Settings. Shown online only;
/// the move itself is refused by the flow unless the account is complete
/// and holds the wallet's key.
#[component]
pub(in crate::ui) fn VectorMigrateSection(
    wallet: WalletSummary,
    on_done: EventHandler<()>,
) -> Element {
    let session = use_context::<Session>();
    let id = wallet.id;
    let wallets = (session.wallets)().summaries.clone();
    let seeds = (session.wallets)().seeds.clone();
    let now = wallet
        .contract
        .as_ref()
        .and_then(WalletKind::vector_settings)
        .map(|settings| settings.scheme);
    let candidates = session.migration_targets(id);
    let mut chosen = use_signal(|| None::<MigrationTarget>);
    let mut confirming = use_signal(|| false);
    let mut busy = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    // A key no longer offered (taken by another wallet, or removed) is no
    // choice.
    let picked = chosen().and_then(|target| {
        candidates
            .iter()
            .find(|candidate| candidate.target == target)
            .cloned()
    });
    let locked = !session.is_unlocked();
    // Only a complete account the wallet's key signs for can be moved: the
    // Wallets list's last read says which. Nothing is shown while it reads,
    // nor for an account not initialized, part way or moved already, whose
    // own notes say what to do.
    let ready = try_use_context::<super::vector_row::VectorReads>()
        .zip(
            wallet
                .contract
                .as_ref()
                .and_then(WalletKind::vector_account),
        )
        .is_some_and(|(reads, account)| reads.ready(&account));

    let build = move |_| {
        error.set(None);
        let Some(target) = chosen() else {
            error.set(Some("Choose the key to move the account to.".into()));
            return;
        };
        session.when_unlocked(CHANGE_WALLET, move || {
            busy.set(true);
            spawn(async move {
                let made = crate::actions::wallets::migrate_vector(session, id, target).await;
                busy.set(false);
                match made {
                    Ok(()) => on_done.call(()),
                    Err(why) => error.set(Some(why)),
                }
            });
        });
    };

    let options: Vec<(String, String, String)> = candidates
        .iter()
        .map(|candidate| {
            (
                target_value(candidate.target),
                target_name(candidate, &wallets, &seeds),
                key_tip(candidate.scheme, &candidate.key),
            )
        })
        .collect();

    if !ready {
        return rsx! {};
    }

    rsx! {
        section { class: "vector-migrate", aria_label: "Move to another key",
            h4 { class: "eyebrow", "Move to another key" }
            p { class: "hint",
                "Moves this wallet to another key of this device. Address, funds and name stay."
            }
            if candidates.is_empty() {
                p { class: "note", role: "status",
                    if locked {
                        "No wallet's Ed25519 key here can take it. Unlock the vault to see the post-quantum keys of your accounts too."
                    } else {
                        "No key here can take it: each key of this device that can sign for a Vector wallet signs for one already. Add a key to an account with its +, or add an Ed25519 wallet, first."
                    }
                }
            } else {
                div { class: "settings-grid",
                    div { class: "setting-row",
                        label { class: "setting-label", r#for: "vector-migrate-key", "New key" }
                        div { class: "setting-value",
                            select {
                                id: "vector-migrate-key",
                                onchange: move |evt| {
                                    error.set(None);
                                    confirming.set(false);
                                    let value = evt.value();
                                    chosen.set(
                                        session
                                            .migration_targets(id)
                                            .into_iter()
                                            .map(|candidate| candidate.target)
                                            .find(|target| target_value(*target) == value),
                                    );
                                },
                                option { value: "", selected: picked.is_none(), disabled: true, "Choose a key…" }
                                for (value, name, title) in options {
                                    option {
                                        key: "{value}",
                                        value: "{value}",
                                        title: "{title}",
                                        selected: picked.as_ref().is_some_and(|picked| target_value(picked.target) == value),
                                        "{name}"
                                    }
                                }
                            }
                        }
                    }
                }
                if let Some(picked) = picked.clone() {
                    p { class: "warn",
                        {
                            format!(
                                "After the move only {} signs for this wallet. {} can no longer act.",
                                target_name(&picked, &wallets, &seeds),
                                now.map_or("The current key".to_string(), |now| format!(
                                    "The current {} key",
                                    now.label()
                                )),
                            )
                        }
                    }
                    if let Some(warning) = move_warning(picked.scheme) {
                        p { class: "warn", "{warning}" }
                    }
                    for note in move_notes(picked.scheme) {
                        p { class: "hint", key: "{note}", "{note}" }
                    }
                }
                div { class: "btn-row",
                    if confirming() {
                        button { class: "ghost",
                            r#type: "button",
                            onclick: move |_| confirming.set(false),
                            "Keep this key"
                        }
                        button { class: "danger solid",
                            r#type: "button",
                            disabled: busy() || picked.is_none(),
                            onclick: build,
                            if busy() { "Preparing…" } else { "Move and sign" }
                        }
                    } else {
                        button { class: "ghost",
                            r#type: "button",
                            disabled: picked.is_none(),
                            onclick: move |_| {
                                error.set(None);
                                confirming.set(true);
                            },
                            "Move to this key"
                        }
                    }
                }
            }
            if let Some(why) = error() {
                p { class: "error", role: "alert", "{why}" }
            }
        }
    }
}
