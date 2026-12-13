//! Existing wallet: a recovery phrase typed in, and the accounts derived from
//! it. By default the words make an account, kept once, and each number
//! ticked gets its key; or they are kept with each wallet, as before
//! accounts.

use super::*;
use crate::state::forms::keys_here;
use wallet_core::SeedId;

/// The choice between an account and words kept with each wallet, and what
/// it means for the derivation path. On both Seed phrase forms.
#[component]
pub(in crate::ui) fn KeepWordsChoice(state: ModalState) -> Element {
    let session = use_context::<Session>();
    let form = session.forms.wallet;
    let mut keep_words = form.keep_words;
    let mut error = form.error;

    rsx! {
        div { class: "keep-words",
            label { class: "check",
                input {
                    r#type: "checkbox",
                    checked: keep_words(),
                    onchange: move |evt| {
                        keep_words.set(evt.checked());
                        error.set(None);
                        invalidate_seed(state.tail, state.generation);
                    },
                }
                "Keep these words with each wallet instead"
            }
            p { class: "hint",
                if keep_words() {
                    "Each wallet keeps its own copy of the words, at the derivation path you choose. No account is made, so no other kind of wallet comes from them. A custom path that is none of these is the exception: its wallet goes into the account of the words."
                } else {
                    "An account keeps the words once and makes its keys at m/44'/501'/n'/0' only. To use another derivation path, keep the words with each wallet."
                }
            }
        }
    }
}

#[component]
pub(in crate::ui) fn SeedImportFields(
    state: ModalState,
    accounts: Memo<SeedAccounts>,
    /// The account these words make, when it is already here.
    known: Option<(SeedId, String)>,
) -> Element {
    let session = use_context::<Session>();
    let form = session.forms.wallet;
    let mut secret = form.secret;
    let mut passphrase = form.passphrase;
    let mut path_template = form.path_template;
    let keep_words = form.keep_words;
    let mut error = form.error;
    let mut path_custom = state.path_custom;
    let generation = (state.generation)();
    let tail = (state.tail)();
    let rows = shown_seed_rows(&accounts().rows, &tail, generation);
    let account = !keep_words();
    // Numbers whose key the account already has: shown, and not added again.
    let added = match &known {
        Some((seed, _)) => keys_here(&(session.wallets)().summaries, *seed),
        None => Vec::new(),
    };
    let more_from = listed_path(keep_words(), &path_template()).to_string();
    // Wallet-core says which paths are of no number: those go into the
    // account of the words, not stored with them.
    let own_path = !account && rows.iter().any(|row| wallet_core::of_no_number(&row.path));

    rsx! {
        label { "Recovery phrase"
            textarea {
                placeholder: "12 or 24 words",
                autocomplete: "off",
                autocapitalize: "off",
                autocorrect: "off",
                spellcheck: "false",
                value: "{secret}",
                oninput: move |e| {
                    secret.set(e.value());
                    error.set(None);
                    invalidate_seed(state.tail, state.generation);
                },
            }
        }
        label { "Passphrase (optional)"
            input {
                r#type: "password",
                // Part of the seed, not a password to offer to save.
                autocomplete: "off",
                value: "{passphrase}",
                oninput: move |e| {
                    passphrase.set(e.value());
                    error.set(None);
                    invalidate_seed(state.tail, state.generation);
                },
            }
        }
        if account {
            p { class: "hint",
                "The passphrase applies to every wallet of the account."
            }
        }
        KeepWordsChoice { state }
        if !account {
            label { "Derivation path"
                select {
                    onchange: move |evt| {
                        let value = evt.value();
                        error.set(None);
                        invalidate_seed(state.tail, state.generation);
                        if value == "custom" {
                            path_custom.set(true);
                        } else {
                            path_custom.set(false);
                            path_template.set(value);
                        }
                    },
                    for (path, name) in PATH_PRESETS {
                        option {
                            value: "{path}",
                            selected: !path_custom() && path_template() == *path,
                            "{name} ({path})"
                        }
                    }
                    option {
                        value: "custom",
                        selected: path_custom(),
                        "Custom"
                    }
                }
            }
            if path_custom() {
                label { "Custom path"
                    input {
                        r#type: "text",
                        placeholder: "m/44'/501'/*'/0'",
                        value: "{path_template}",
                        oninput: move |evt| {
                            path_template.set(evt.value());
                            error.set(None);
                            invalidate_seed(state.tail, state.generation);
                        },
                    }
                }
            }
        }
        if own_path {
            p { class: "note account-here",
                "A wallet at a path of your own goes into the account of these words, under Other paths, and the words are kept once, by the account. If the account is not here yet, it is made and named as above."
            }
        }
        if let Some((_, name)) = known.as_ref().filter(|_| account) {
            p { class: "note account-here",
                "These words are already the account {name}. The numbers you tick are added to it."
            }
        }
        if !rows.is_empty() {
            if account {
                p { class: "hint",
                    "Tick the numbers to add: each gets its key. Number 0 is the account itself, and the others are its sub-accounts."
                }
            }
            ul { class: "derive-list",
                for row in rows {
                    {
                        let here = account && added.contains(&row.index);
                        let name = match row.index {
                            0 => "The account itself".to_string(),
                            n => format!("Sub-account {n}"),
                        };
                        rsx! {
                            li { class: if here { "derive-row added" } else { "derive-row" }, key: "{row.path}",
                                input {
                                    r#type: "checkbox",
                                    checked: row.checked || here,
                                    disabled: here,
                                    onchange: move |_| {
                                        toggle_seed(state.tail, *state.generation.peek(), row.index)
                                    },
                                }
                                div {
                                    if account {
                                        div { class: "derive-name",
                                            span { "{name}" }
                                            if here {
                                                span { class: "chip", "added" }
                                            }
                                        }
                                    }
                                    code { class: "mono", "{row.path}" }
                                    div { class: "addr-full",
                                        code { class: "mono", "{row.pubkey}" }
                                        CopyButton { text: row.pubkey.to_string() }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if more_from.contains('*') {
                button {
                    onclick: move |_| {
                        let generation = *state.generation.peek();
                        let start = next_seed_index(
                            accounts.peek().rows.len(),
                            &state.tail.peek(),
                            generation,
                        );
                        match derive_batch(
                            &secret.read(),
                            &passphrase.read(),
                            &more_from,
                            start,
                            DERIVE_BATCH,
                        ) {
                            Ok(more) if !more.is_empty() => {
                                push_seed_rows(state.tail, generation, more);
                                error.set(None);
                            }
                            Ok(_) => error.set(Some("This path has no * to continue from.".into())),
                            Err(err) => error.set(Some(err)),
                        }
                    },
                    "Derive more"
                }
            }
        }
    }
}
