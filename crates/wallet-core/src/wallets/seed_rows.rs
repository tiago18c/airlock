//! Which wallet stands for a key of a number, and which for the number
//! (D27).
//!
//! A number's keys each have the wallets made of them: the Ed25519 key its
//! own wallet, its programmatic signer and its Vector wallet; an ML-DSA-44
//! key its own wallet, at its typed signer address, and its Vector wallet;
//! any other post-quantum key its Vector wallet. Each key with a wallet has a **default**, the one
//! that stands for it: the one chosen ([`SubAccount::key_defaults`]) while
//! it is here, else the key's own wallet, else the first of its wallets.
//!
//! The number's default (`SubAccount.default`) is always the default of its
//! key. So choosing the number's default makes it its key's default too, and
//! choosing another default for the key that stands for the number moves
//! the number's default with it. A number with no default chosen, or whose
//! choice is not here, is stood for by its Ed25519 key's default, or where
//! that key has no wallet here, by the first post-quantum key's.
//!
//! The rules read which kinds are here (`here`), as a screen's view and the
//! vault both know it, so a screen asks these and decides nothing itself.

use crate::ids::{SeedId, WalletId};
use crate::wallets::seed_ops::SEED_SCHEMES;
use crate::wallets::seeds::{SeedKind, SubAccount};
use crate::wallets::vault::VaultData;
use crate::wallets::vector::SchemeId;

/// The wallets a key of `scheme` can have at a number, in the order a row
/// lists them: its own wallet first.
pub fn key_kinds(scheme: SchemeId) -> Vec<SeedKind> {
    match scheme {
        SchemeId::Ed25519 => vec![SeedKind::Key, SeedKind::Signer, SeedKind::Vector { scheme }],
        // The key's own wallet, at its typed signer address, then the
        // Vector wallet it controls.
        SchemeId::MlDsa44 => vec![
            SeedKind::TypedSigner { scheme },
            SeedKind::Vector { scheme },
        ],
        SchemeId::Falcon512 | SchemeId::Xmss | SchemeId::Mayo2 => {
            vec![SeedKind::Vector { scheme }]
        }
    }
}

/// The keys of a number in the order its card lists them: Ed25519, then
/// each post-quantum scheme an account makes.
pub fn key_order() -> impl Iterator<Item = SchemeId> {
    std::iter::once(SchemeId::Ed25519).chain(SEED_SCHEMES)
}

impl SubAccount {
    /// The wallet that stands for the key of `scheme`, of the kinds `here`.
    /// `None` when the key has no wallet here.
    pub fn key_default(&self, scheme: SchemeId, here: &[SeedKind]) -> Option<SeedKind> {
        let mine: Vec<SeedKind> = key_kinds(scheme)
            .into_iter()
            .filter(|kind| here.contains(kind))
            .collect();
        let first = *mine.first()?;
        // The number's own choice is its key's default, whatever the key
        // keeps: a vault written before keys had defaults says only that.
        let number = self
            .default
            .filter(|chosen| chosen.key_scheme() == scheme && mine.contains(chosen));
        let chosen = self
            .key_defaults
            .iter()
            .copied()
            .find(|chosen| chosen.key_scheme() == scheme && mine.contains(chosen));
        Some(number.or(chosen).unwrap_or(first))
    }

    /// The wallet that stands for the number, of the kinds `here`: its
    /// choice while it is here, else its Ed25519 key's default, else the
    /// first post-quantum key's. `None` when no key has a wallet here.
    pub fn number_default(&self, here: &[SeedKind]) -> Option<SeedKind> {
        if let Some(chosen) = self.default.filter(|chosen| here.contains(chosen)) {
            return Some(chosen);
        }
        key_order().find_map(|scheme| self.key_default(scheme, here))
    }

    /// Choose `kind` as the default of its key. When that key stands for
    /// the number, the number's default moves to `kind` too.
    pub fn choose_key_default(&mut self, kind: SeedKind, here: &[SeedKind]) {
        let scheme = kind.key_scheme();
        let stands_for_number = self
            .number_default(here)
            .is_some_and(|now| now.key_scheme() == scheme);
        self.key_defaults
            .retain(|chosen| chosen.key_scheme() != scheme);
        self.key_defaults.push(kind);
        if stands_for_number && self.default.is_some() {
            self.default = Some(kind);
        }
    }

    /// Choose the number's default. `Some(kind)` makes it its key's default
    /// too; `None` leaves the number to its Ed25519 key's default.
    pub fn choose_default(&mut self, kind: Option<SeedKind>) {
        self.default = kind;
        if let Some(kind) = kind {
            let scheme = kind.key_scheme();
            self.key_defaults
                .retain(|chosen| chosen.key_scheme() != scheme);
            self.key_defaults.push(kind);
        }
    }
}

impl VaultData {
    /// The kinds whose wallets are here at number `sub` of the account.
    pub fn kinds_here(&self, seed: SeedId, sub: u32) -> Vec<SeedKind> {
        key_order()
            .flat_map(key_kinds)
            .filter(|kind| self.seed_wallet(seed, sub, *kind).is_some())
            .collect()
    }

    /// Choose the wallet of `kind` as the default of its key at number
    /// `sub`, moving the number's default with it when that key stands for
    /// the number. Nothing changes when that wallet is not here.
    pub fn set_key_default(&mut self, seed: SeedId, sub: u32, kind: SeedKind) {
        let here = self.kinds_here(seed, sub);
        if !here.contains(&kind) {
            return;
        }
        if let Some(open) = self
            .seeds
            .iter_mut()
            .find(|record| record.id == seed)
            .and_then(|record| record.sub_mut(sub))
        {
            open.choose_key_default(kind, &here);
        }
    }

    /// The wallet that stands for the key of `scheme` at number `sub`.
    pub fn key_default_wallet(&self, seed: SeedId, sub: u32, scheme: SchemeId) -> Option<WalletId> {
        let open = self
            .seeds
            .iter()
            .find(|record| record.id == seed)?
            .sub(sub)?;
        let kind = open.key_default(scheme, &self.kinds_here(seed, sub))?;
        self.seed_wallet(seed, sub, kind)
    }
}

#[cfg(test)]
#[path = "seed_rows_tests.rs"]
mod tests;
