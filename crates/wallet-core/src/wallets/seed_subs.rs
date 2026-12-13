//! Adding a sub-account with its name, and removing one that is empty.
//!
//! A sub-account is added at the lowest number not open (D24): the keys of
//! a number are the same keys whenever it is opened, so a number removed is
//! the one added next. It is named as it is added, in the same change of the
//! vault, by the rule [`sub_label`] writes.
//!
//! A sub-account is removed only when it is empty (D25): no wallet of the
//! vault is of its number, and it notes no wallet closed on chain, since
//! that note is what keeps a closed key from being added again. Its
//! post-quantum keys go with it: they come back from the recovery phrase.

use crate::ids::SeedId;
use crate::wallets::roster::RosterError;
use crate::wallets::seeds::SeedRecord;
use crate::wallets::vault::VaultData;

/// A sub-account's name as it is kept: trimmed, and `None` when nothing is
/// left. The one place the rule is written.
pub fn sub_label(label: Option<&str>) -> Option<String> {
    label
        .map(str::trim)
        .filter(|label| !label.is_empty())
        .map(str::to_string)
}

impl SeedRecord {
    /// The number "Add sub-account" adds: the lowest one from 1 that is not
    /// open, so a sub-account removed is the next one added again.
    pub fn next_sub(&self) -> u32 {
        (1..=u32::MAX)
            .find(|index| self.sub(*index).is_none())
            .unwrap_or(u32::MAX)
    }
}

impl VaultData {
    /// Open sub-account `sub` of the account, named `label` (see
    /// [`sub_label`]). Refused for number 0, for a number already open, and
    /// when the account's seed is on another device. Nothing changes on a
    /// refusal.
    pub fn add_sub(
        &mut self,
        seed: SeedId,
        sub: u32,
        label: Option<&str>,
    ) -> Result<(), RosterError> {
        if sub == 0 {
            return Err(RosterError::NotASub);
        }
        let record = self
            .seeds
            .iter()
            .find(|record| record.id == seed)
            .ok_or(RosterError::NoSuchSeed)?;
        if record.sub(sub).is_some() {
            return Err(RosterError::SubOpen(sub));
        }
        self.open_sub(seed, sub)?;
        self.set_sub_label(seed, sub, label);
        Ok(())
    }

    /// Whether sub-account `sub` of the account can be removed, and why not
    /// when it cannot: number 0 is the account itself, a sub-account with a
    /// wallet keeps it, and one that notes a wallet closed on chain keeps
    /// that note. A number not open is removable: removing it changes
    /// nothing.
    pub fn sub_removable(&self, seed: SeedId, sub: u32) -> Result<(), RosterError> {
        if sub == 0 {
            return Err(RosterError::NotASub);
        }
        let record = self
            .seeds
            .iter()
            .find(|record| record.id == seed)
            .ok_or(RosterError::NoSuchSeed)?;
        let wallets = self
            .wallets
            .iter()
            .filter(|wallet| {
                wallet
                    .source
                    .as_ref()
                    .is_some_and(|source| source.is_at(seed, sub))
            })
            .count();
        if wallets > 0 {
            return Err(RosterError::SubHasWallets(wallets));
        }
        if let Some(kind) = record.sub(sub).and_then(|open| open.closed.first()) {
            return Err(RosterError::SubClosed(kind.label()));
        }
        Ok(())
    }

    /// Remove sub-account `sub` of the account, with the keys added there.
    /// Refused as [`Self::sub_removable`] says, with nothing changed. On a
    /// device without the account's seed it drops the record as well.
    pub fn remove_sub(&mut self, seed: SeedId, sub: u32) -> Result<(), RosterError> {
        self.sub_removable(seed, sub)?;
        if let Some(record) = self.seeds.iter_mut().find(|record| record.id == seed) {
            record.subs.retain(|open| open.index != sub);
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "seed_subs_tests.rs"]
mod tests;
