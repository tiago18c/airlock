//! What the Add wallet modal keeps while it is open, and saving what it holds.

use super::*;
use crate::state::forms::AccountRequest;
use wallet_core::{Bip39Seed, SeedMark, SeedRecord};

#[derive(Clone, PartialEq, Eq)]
pub(in crate::ui) struct DerivedRow {
    pub(in crate::ui) index: u32,
    pub(in crate::ui) path: String,
    pub(in crate::ui) pubkey: Pubkey,
    pub(in crate::ui) checked: bool,
}

/// The first accounts derived from a seed phrase, or why that failed.
#[derive(Clone, PartialEq, Eq)]
pub(in crate::ui) struct SeedAccounts {
    pub(in crate::ui) rows: Vec<DerivedRow>,
    pub(in crate::ui) error: Option<String>,
    /// The mark of the words and passphrase, which finds their account when
    /// it is already here.
    pub(in crate::ui) mark: Option<SeedMark>,
}

/// Accounts past the first batch, and checkbox flips, for one generation of
/// the phrase, passphrase and path. A newer generation ignores this.
#[derive(Clone, PartialEq, Eq, Default)]
pub(in crate::ui) struct SeedTail {
    pub(in crate::ui) generation: u64,
    pub(in crate::ui) rows: Vec<DerivedRow>,
    pub(in crate::ui) flipped: Vec<u32>,
}

/// What the modal's own fields keep besides the shared form.
#[derive(Clone, Copy, PartialEq)]
pub(in crate::ui) struct ModalState {
    /// Extra derived accounts and checkbox flips.
    pub(in crate::ui) tail: Signal<SeedTail>,
    /// Bumped when the phrase, passphrase or path changes, so `tail` no longer applies.
    pub(in crate::ui) generation: Signal<u64>,
    /// The words of a new seed phrase were written down.
    pub(in crate::ui) written: Signal<bool>,
    /// How many words a new seed phrase has.
    pub(in crate::ui) words: Signal<usize>,
    /// A derivation path typed by hand is in use.
    pub(in crate::ui) path_custom: Signal<bool>,
    /// An account is being added: its keys take a moment.
    pub(in crate::ui) busy: Signal<bool>,
}

/// Drop extra accounts and checkbox flips. Call when the phrase, passphrase or path changes.
pub(in crate::ui) fn invalidate_seed(mut tail: Signal<SeedTail>, mut generation: Signal<u64>) {
    generation += 1;
    tail.set(SeedTail::default());
}

/// The path the accounts of a typed phrase are listed at: the one chosen
/// when the words are kept with each wallet, and otherwise the one an
/// account makes its keys at, whose `*` is the number.
pub(in crate::ui) fn listed_path(keep_words: bool, template: &str) -> &str {
    if keep_words {
        template.trim()
    } else {
        SOLANA_PATH_TEMPLATE
    }
}

/// First batch only. A phrase that is not 12, 15, 18, 21 or 24 words does not
/// derive, and it is not an error: the field is still being typed.
pub(in crate::ui) fn seed_accounts(
    mode: AddWalletMode,
    creating: bool,
    phrase: &str,
    pass: &str,
    template: &str,
) -> SeedAccounts {
    let none = SeedAccounts {
        rows: Vec::new(),
        error: None,
        mark: None,
    };
    if mode != AddWalletMode::Seed || creating || !complete_phrase(phrase) {
        return none;
    }
    let mark = Bip39Seed::from_phrase(phrase, pass)
        .ok()
        .map(|seed| SeedMark(seed.mark()));
    match derive_batch(phrase, pass, template, 0, DERIVE_BATCH) {
        Ok(rows) => SeedAccounts {
            rows,
            error: None,
            mark,
        },
        Err(err) => SeedAccounts {
            error: Some(err),
            ..none
        },
    }
}

/// The account of `mark` when it is already here.
pub(in crate::ui) fn account_here(
    seeds: &[SeedRecord],
    mark: Option<SeedMark>,
) -> Option<&SeedRecord> {
    let mark = mark?;
    seeds.iter().find(|seed| seed.mark == mark)
}

/// The numbers ticked in the list, for an account: each row's number is
/// its `*`.
pub(in crate::ui) fn ticked_numbers(rows: &[DerivedRow]) -> Vec<u32> {
    rows.iter()
        .filter(|row| row.checked)
        .map(|row| row.index)
        .collect()
}

/// Add the account of the words in the form, and the Key of each number
/// `numbers` names, away from the click: its keys take a moment. The modal
/// shows it is working, and closes once it is done. The form keeps no word
/// once the account is made from them.
pub(in crate::ui) fn save_account(
    session: Session,
    form: WalletForm,
    mut busy: Signal<bool>,
    numbers: Vec<u32>,
) {
    if *busy.peek() {
        return;
    }
    let mut error = form.error;
    error.set(None);
    let made_here = *form.creating.peek();
    let request = AccountRequest {
        label: form.label.peek().trim().to_string(),
        numbers,
        made_here,
    };
    busy.set(true);
    spawn(async move {
        let added = form.add_account(session, request).await;
        busy.set(false);
        match added {
            Ok(_) => {
                let mut modal_open = form.modal_open;
                form.clear();
                modal_open.set(false);
                crate::actions::network::start_refresh(session);
            }
            Err(err) => error.set(Some(err)),
        }
    });
}

fn complete_phrase(phrase: &str) -> bool {
    matches!(phrase.split_whitespace().count(), 12 | 15 | 18 | 21 | 24)
}

/// The first batch plus any later pages, with checkbox flips applied.
pub(in crate::ui) fn shown_seed_rows(
    base: &[DerivedRow],
    tail: &SeedTail,
    generation: u64,
) -> Vec<DerivedRow> {
    let mut rows = base.to_vec();
    if tail.generation != generation {
        return rows;
    }
    rows.extend(tail.rows.iter().cloned());
    for row in &mut rows {
        if tail.flipped.contains(&row.index) {
            row.checked = !row.checked;
        }
    }
    rows
}

/// Where "Derive more" starts, counting only pages for this generation.
pub(in crate::ui) fn next_seed_index(base_len: usize, tail: &SeedTail, generation: u64) -> u32 {
    let extra = if tail.generation == generation {
        tail.rows.len()
    } else {
        0
    };
    (base_len + extra) as u32
}

pub(in crate::ui) fn toggle_seed(mut tail: Signal<SeedTail>, generation: u64, index: u32) {
    let mut tail = tail.write();
    if tail.generation != generation {
        tail.generation = generation;
        tail.rows.clear();
        tail.flipped.clear();
    }
    if let Some(pos) = tail.flipped.iter().position(|item| *item == index) {
        tail.flipped.remove(pos);
    } else {
        tail.flipped.push(index);
    }
}

pub(in crate::ui) fn push_seed_rows(
    mut tail: Signal<SeedTail>,
    generation: u64,
    more: Vec<DerivedRow>,
) {
    let mut tail = tail.write();
    if tail.generation != generation {
        tail.generation = generation;
        tail.rows.clear();
        tail.flipped.clear();
    }
    tail.rows.extend(more);
}

/// Show the form for `kind`, to make a wallet when `creating` and to bring
/// one in otherwise. A secret typed or made for another form is wiped.
pub(in crate::ui) fn show(
    form: WalletForm,
    state: ModalState,
    creating: bool,
    kind: AddWalletMode,
) {
    let kind = if creating && !kind.can_create() {
        AddWalletMode::Seed
    } else {
        kind
    };
    if (form.creating)() == creating && (form.mode)() == kind {
        return;
    }
    let (mut secret, mut error) = (form.secret, form.error);
    let (mut now_creating, mut mode) = (form.creating, form.mode);
    let mut written = state.written;
    secret.write().zeroize();
    error.set(None);
    invalidate_seed(state.tail, state.generation);
    written.set(false);
    if creating && kind == AddWalletMode::Seed {
        secret.set(wallet_core::new_phrase((state.words)()));
    }
    now_creating.set(creating);
    mode.set(kind);
}

pub(in crate::ui) fn derive_batch(
    phrase: &str,
    passphrase: &str,
    template: &str,
    start: u32,
    count: u32,
) -> Result<Vec<DerivedRow>, String> {
    let accounts = wallet_core::derive_batch(phrase, passphrase, template, start, count)
        .map_err(|err| err.to_string())?;
    Ok(accounts
        .into_iter()
        .map(|account| DerivedRow {
            checked: account.index == 0,
            index: account.index,
            path: account.path,
            pubkey: account.pubkey,
        })
        .collect())
}

pub(in crate::ui) fn save_wallet(session: Session, form: WalletForm, derived: &[DerivedRow]) {
    let mut error = form.error;
    let mut modal_open = form.modal_open;
    error.set(None);
    let label_text = form.label.read().trim().to_string();
    if label_text.is_empty() {
        error.set(Some("Label is required.".into()));
        return;
    }
    let signers = match (form.mode)() {
        AddWalletMode::Offline
        | AddWalletMode::FromDevice
        | AddWalletMode::Hardware
        | AddWalletMode::SeedVault
        | AddWalletMode::Programmatic
        | AddWalletMode::Vector
        | AddWalletMode::Squads => {
            return;
        }
        AddWalletMode::PrivateKey => {
            match NewSigner::from_private_key(&label_text, &form.secret.read()) {
                Ok(signer) => vec![signer],
                Err(err) => {
                    error.set(Some(err.to_string()));
                    return;
                }
            }
        }
        // A new phrase: its first account, with no passphrase.
        AddWalletMode::Seed if (form.creating)() => {
            let first =
                wallet_core::derive_batch(&form.secret.read(), "", SOLANA_PATH_TEMPLATE, 0, 1);
            match first {
                Ok(accounts) => {
                    NewSigner::from_seed_accounts(&label_text, &form.secret.read(), "", &accounts)
                }
                Err(err) => {
                    error.set(Some(err.to_string()));
                    return;
                }
            }
        }
        AddWalletMode::Seed => {
            let chosen: Vec<DerivedAccount> = derived
                .iter()
                .filter(|row| row.checked)
                .map(|row| DerivedAccount {
                    index: row.index,
                    path: row.path.clone(),
                    pubkey: row.pubkey,
                })
                .collect();
            if chosen.is_empty() {
                error.set(Some("Select at least one derived account.".into()));
                return;
            }
            NewSigner::from_seed_accounts(
                &label_text,
                &form.secret.read(),
                &form.passphrase.read(),
                &chosen,
            )
        }
    };
    // A wallet at a path of the person's own goes into the phrase's
    // account (D23): wallet-core decides, from the path.
    let stored = match (form.mode)() {
        AddWalletMode::Seed if !(form.creating)() => session.add_phrase_wallets(
            &label_text,
            &form.secret.read(),
            &form.passphrase.read(),
            signers,
        ),
        _ => session.add_signers(signers),
    };
    if let Err(err) = stored {
        error.set(Some(err.to_string()));
        return;
    }
    form.clear();
    modal_open.set(false);
    crate::actions::network::start_refresh(session);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_partial_phrase_does_not_derive() {
        let phrase = "one two three four five six seven eight nine ten eleven";
        let got = seed_accounts(AddWalletMode::Seed, false, phrase, "", SOLANA_PATH_TEMPLATE);
        assert!(got.rows.is_empty());
        assert!(got.error.is_none());
    }

    #[test]
    fn twelve_words_list_the_first_batch() {
        let phrase = wallet_core::new_phrase(12);
        let got = seed_accounts(
            AddWalletMode::Seed,
            false,
            &phrase,
            "",
            SOLANA_PATH_TEMPLATE,
        );
        assert!(got.error.is_none(), "{:?}", got.error);
        assert_eq!(got.rows.len(), DERIVE_BATCH as usize);
        assert!(got.rows[0].checked);
        assert!(!got.rows[1].checked);
    }

    #[test]
    fn an_account_lists_its_numbers_at_its_own_path_whatever_path_was_chosen() {
        // Words kept with each wallet list at the path chosen.
        assert_eq!(listed_path(true, " m/44'/501'/0'/0' "), "m/44'/501'/0'/0'");
        // An account makes its keys at m/44'/501'/n'/0' only.
        assert_eq!(listed_path(false, "m/44'/501'/0'/0'"), SOLANA_PATH_TEMPLATE);
        let phrase = wallet_core::new_phrase(12);
        let got = seed_accounts(
            AddWalletMode::Seed,
            false,
            &phrase,
            "",
            listed_path(false, "m/44'/501'/0'/0'"),
        );
        let numbers: Vec<u32> = got.rows.iter().map(|row| row.index).collect();
        assert_eq!(numbers, (0..DERIVE_BATCH).collect::<Vec<_>>());
        assert_eq!(got.rows[2].path, "m/44'/501'/2'/0'");
        // Number 0 is ticked to start with, and only it.
        assert_eq!(ticked_numbers(&got.rows), [0]);
    }

    #[test]
    fn the_words_find_their_account_by_its_mark_under_their_passphrase() {
        let phrase = wallet_core::new_phrase(12);
        let got = seed_accounts(
            AddWalletMode::Seed,
            false,
            &phrase,
            "salt",
            SOLANA_PATH_TEMPLATE,
        );
        let seed = Bip39Seed::from_phrase(&phrase, "salt").unwrap();
        let account = SeedRecord::new("Treasury", &seed, false).unwrap();
        assert_eq!(got.mark, Some(account.mark));
        let seeds = vec![account.without_secret()];
        assert_eq!(
            account_here(&seeds, got.mark).map(|seed| seed.label.as_str()),
            Some("Treasury")
        );
        // Another passphrase is another account.
        let other = seed_accounts(
            AddWalletMode::Seed,
            false,
            &phrase,
            "",
            SOLANA_PATH_TEMPLATE,
        );
        assert!(other.mark.is_some());
        assert!(account_here(&seeds, other.mark).is_none());
        // Words still being typed find nothing.
        let partial = seed_accounts(
            AddWalletMode::Seed,
            false,
            "abandon",
            "",
            SOLANA_PATH_TEMPLATE,
        );
        assert!(partial.mark.is_none());
        assert!(account_here(&seeds, partial.mark).is_none());
    }

    #[test]
    fn the_numbers_ticked_are_the_ones_added() {
        let phrase = wallet_core::new_phrase(12);
        let base = seed_accounts(
            AddWalletMode::Seed,
            false,
            &phrase,
            "",
            SOLANA_PATH_TEMPLATE,
        )
        .rows;
        let tail = SeedTail {
            generation: 1,
            rows: Vec::new(),
            flipped: vec![0, 3],
        };
        // Number 0 unticked, number 3 ticked.
        assert_eq!(ticked_numbers(&shown_seed_rows(&base, &tail, 1)), [3]);
        // Nothing ticked: the form adds number 0's key.
        let none = SeedTail {
            generation: 1,
            rows: Vec::new(),
            flipped: vec![0],
        };
        assert!(ticked_numbers(&shown_seed_rows(&base, &none, 1)).is_empty());
        assert_eq!(crate::state::forms::numbers_to_add(&[], &[]), [0]);
    }

    #[test]
    fn creating_a_seed_does_not_list_accounts() {
        let phrase = wallet_core::new_phrase(12);
        let got = seed_accounts(AddWalletMode::Seed, true, &phrase, "", SOLANA_PATH_TEMPLATE);
        assert!(got.rows.is_empty());
        assert!(got.error.is_none());
    }
}
