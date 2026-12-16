//! The names an account gives its wallets, and how they follow it.
//!
//! A wallet added from an account with no name typed is named by
//! [`default_label`]: which number of the account it is of, " · ", and its
//! kind, "Treasury · Ed25519", "Treasury 2 · Programmatic signer", "Payroll
//! of Treasury · Vector · XMSS". The name is kept in the wallet's record, and
//! in the address book, as any wallet's name is.
//!
//! Renaming the account or one of its sub-accounts renames the wallets whose
//! name is still the default it gave them (D35): a name exactly what
//! [`default_label`] made under the old names, or under an ending an earlier
//! build wrote, takes the new names and keeps its ending. Any other name was
//! typed, and is kept. Whether a name was typed is not stored, so a name
//! typed equal to the default follows too, and a name made stale by a rename
//! before this rule is left as it is.

use crate::book::address_book::AddressBook;
use crate::ids::{SeedId, WalletId};
use crate::wallets::seed_subs::sub_label;
use crate::wallets::seeds::{SeedKind, SeedRecord};
use crate::wallets::vault::VaultData;
use solana_pubkey::Pubkey;

/// Which number of the account `account_label` a wallet's name says it is
/// of, before its kind: the account's name for number 0, the sub-account's
/// name and its account's when it has one, "Payroll of Treasury" as a
/// sentence names it (D31), and the account's name with the number while it
/// has none, "Treasury 2".
pub fn number_label(account_label: &str, sub: u32, sub_name: Option<&str>) -> String {
    let account = account_label.trim();
    match (sub, sub_label(sub_name)) {
        (0, _) => account.to_string(),
        (_, Some(name)) => format!("{name} of {account}"),
        (n, None) => format!("{account} {n}"),
    }
}

/// The name a wallet of `kind` at number `sub` of the account gets when none
/// is typed: [`number_label`], then its kind. "Treasury · Ed25519",
/// "Treasury 1 · Programmatic signer", "Payroll of Treasury · Ed25519".
pub fn default_label(
    account_label: &str,
    sub: u32,
    sub_name: Option<&str>,
    kind: SeedKind,
) -> String {
    with_ending(&number_label(account_label, sub, sub_name), &kind.label())
}

fn with_ending(number: &str, ending: &str) -> String {
    format!("{number} · {ending}")
}

/// The endings a default name of `kind` has had, today's first. Until #329
/// the Key's wallet was "Key", and until #333 the programmatic signer was
/// "Signer". A Vector wallet's has not changed.
fn default_endings(kind: SeedKind) -> Vec<String> {
    let earlier: &[&str] = match kind {
        SeedKind::Key => &["Key"],
        SeedKind::Signer => &["Signer"],
        SeedKind::Vector { .. } | SeedKind::TypedSigner { .. } => &[],
    };
    std::iter::once(kind.label())
        .chain(earlier.iter().map(|ending| ending.to_string()))
        .collect()
}

impl SeedRecord {
    /// [`number_label`] of number `sub`, under the names this record has.
    pub fn number_label(&self, sub: u32) -> String {
        let name = self.sub(sub).and_then(|open| open.label.as_deref());
        number_label(&self.label, sub, name)
    }

    /// [`default_label`] of a wallet of `kind` at number `sub`, under the
    /// names this record has.
    pub fn default_label(&self, sub: u32, kind: SeedKind) -> String {
        with_ending(&self.number_label(sub), &kind.label())
    }
}

/// A wallet whose default name followed a rename of its account or of one
/// of its sub-accounts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Relabelled {
    pub wallet: WalletId,
    /// Its address, for the address book. `None` for a wallet with none.
    pub address: Option<Pubkey>,
    pub old: String,
    pub new: String,
}

impl VaultData {
    /// Rename the account. A name empty once trimmed, or the one it has,
    /// changes nothing. Answers the wallets whose default name followed.
    pub fn rename_seed(&mut self, seed: SeedId, label: &str) -> Vec<Relabelled> {
        let label = label.trim();
        let Some(record) = self.seeds.iter_mut().find(|record| record.id == seed) else {
            return Vec::new();
        };
        if label.is_empty() || record.label == label {
            return Vec::new();
        }
        let before = record.without_secret();
        record.label = label.to_string();
        self.follow_names(&before)
    }

    /// Name number `sub` of the account, or clear its name with `None` or
    /// an empty one, by the rule of [`sub_label`]. Answers the wallets whose
    /// default name followed.
    pub fn set_sub_label(
        &mut self,
        seed: SeedId,
        sub: u32,
        label: Option<&str>,
    ) -> Vec<Relabelled> {
        let label = sub_label(label);
        let Some(record) = self.seeds.iter_mut().find(|record| record.id == seed) else {
            return Vec::new();
        };
        let before = record.without_secret();
        let Some(open) = record.sub_mut(sub) else {
            return Vec::new();
        };
        if open.label == label {
            return Vec::new();
        }
        open.label = label;
        self.follow_names(&before)
    }

    /// Give the wallets of the account whose name is still the default it
    /// had under `before` the default it has now, keeping each one's
    /// ending. A wallet at a path of its own has no default, and is left.
    fn follow_names(&mut self, before: &SeedRecord) -> Vec<Relabelled> {
        let Some(after) = self.seeds.iter().find(|record| record.id == before.id) else {
            return Vec::new();
        };
        let after = after.without_secret();
        let mut followed = Vec::new();
        for wallet in &mut self.wallets {
            let Some(source) = wallet.source.as_ref() else {
                continue;
            };
            if source.seed != before.id || source.path.is_some() {
                continue;
            }
            let Some(kind) = wallet.seed_kind() else {
                continue;
            };
            let (was, now) = (
                before.number_label(source.sub),
                after.number_label(source.sub),
            );
            if was == now {
                continue;
            }
            let Some(ending) = default_endings(kind)
                .into_iter()
                .find(|ending| wallet.label == with_ending(&was, ending))
            else {
                continue;
            };
            let new = with_ending(&now, &ending);
            let old = std::mem::replace(&mut wallet.label, new.clone());
            followed.push(Relabelled {
                wallet: wallet.id,
                address: wallet.address(),
                old,
                new,
            });
        }
        followed
    }
}

/// Give the address book the names that followed: an entry of this
/// device's at a wallet's address takes its new name while it still reads
/// the old one. An entry renamed by itself keeps its name, and no other
/// entry is touched.
pub fn follow_in_book(book: &mut AddressBook, followed: &[Relabelled]) {
    let local = book.local_id().to_string();
    for wallet in followed {
        let Some(address) = wallet.address else {
            continue;
        };
        if book
            .get_in(&local, &address)
            .is_some_and(|entry| entry.label == wallet.old)
        {
            book.set_label_in(&local, &address, wallet.new.clone());
        }
    }
}

#[cfg(test)]
#[path = "seed_names_tests.rs"]
mod tests;
